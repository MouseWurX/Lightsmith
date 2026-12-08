// Lightsmith's own unzip: src/zip.js readZipList, safeEntryName and unzip, so an install never needs an outside
// program to open a zip (OpenSCAD's Windows download, Python's NuGet package, ACE-Step's and TRELLIS.2's code, and a
// .zip engine on a Linux without the unzip program). Plain zip (stored or deflate), no encryption, no zip64.
//
// The reader is careful, as Node's is: no entry may land outside the target folder, absolute paths, drive letters,
// "..", Windows stream names and names Windows refuses are turned down, links are skipped, and the unpacked size is
// capped and checked as it inflates (a "zip bomb" stops early). Every error is Node's words.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 20000;
const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const MAX_RATIO: f64 = 1000.0;

/// One entry of a zip's list (readZipList).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub method: u16,
    pub crc: u32,
    pub csize: u64,
    pub usize: u64,
    pub at: u64,
    pub link: bool,
}

/// zlib.crc32.
pub fn crc32(b: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *v = c;
        }
        t
    });
    !b.iter().fold(!0u32, |c, &x| t[((c ^ x as u32) & 0xff) as usize] ^ (c >> 8))
}

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// safeEntryName: a safe relative path for an entry name, or "" when it must be refused.
pub fn safe_entry_name(name: &str) -> String {
    let s = name.replace('\\', "/");
    let b = s.as_bytes();
    if s.is_empty() || s.contains('\0') || s.starts_with('/') || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
        return String::new();
    }
    let all: Vec<&str> = s.split('/').collect();
    let n = all.len();
    let parts: Vec<&str> = all.into_iter().enumerate().filter(|(i, p)| !p.is_empty() || *i == n - 1).map(|(_, p)| p).collect();
    static DEV: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let dev = DEV.get_or_init(|| regex::Regex::new(r"(?i)^(con|prn|aux|nul|com\d|lpt\d)(\.|$)").unwrap());
    for p in &parts {
        if *p == ".." || *p == "." || p.contains(':') || dev.is_match(p) || p.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*') || (c as u32) < 0x20) {
            return String::new();
        }
    }
    parts.join("/")
}

/// Latin-1 bytes as text (Buffer.toString('latin1')).
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// readZipList: the entries, without unpacking. Err for anything Bob won't unpack.
pub fn read_list(zip: &Path) -> Result<(Vec<Entry>, u64), String> {
    let mut f = File::open(zip).map_err(|e| e.to_string())?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    let tail_len = size.min(65557) as usize;
    let mut tail = vec![0u8; tail_len];
    f.seek(SeekFrom::Start(size - tail_len as u64)).map_err(|e| e.to_string())?;
    f.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let eocd = (0..=tail_len.saturating_sub(22)).rev().find(|&i| tail_len >= 22 && u32le(&tail, i) == 0x0605_4b50).ok_or("That doesn't look like a zip file.")?;
    let count = u16le(&tail, eocd + 10) as usize;
    let cd_size = u32le(&tail, eocd + 12) as u64;
    let cd_off = u32le(&tail, eocd + 16) as u64;
    if count == 0xffff || cd_off == 0xffff_ffff {
        return Err("That zip is in the extra-large (zip64) format, which Bob can't unpack yet.".into());
    }
    if count > MAX_ENTRIES {
        return Err(format!("That zip has more than {MAX_ENTRIES} files."));
    }
    if cd_off + cd_size > size {
        return Err("That zip file is damaged.".into());
    }
    let mut cd = vec![0u8; cd_size as usize];
    f.seek(SeekFrom::Start(cd_off)).map_err(|e| e.to_string())?;
    f.read_exact(&mut cd).map_err(|e| e.to_string())?;
    let damaged = || "That zip file is damaged.".to_string();
    let mut list = Vec::new();
    let (mut p, mut total) = (0usize, 0u64);
    for _ in 0..count {
        if p + 46 > cd.len() || u32le(&cd, p) != 0x0201_4b50 {
            return Err(damaged());
        }
        let flags = u16le(&cd, p + 8);
        let method = u16le(&cd, p + 10);
        let crc = u32le(&cd, p + 16);
        let csize = u32le(&cd, p + 20) as u64;
        let usize_ = u32le(&cd, p + 24) as u64;
        let (nlen, xlen, clen) = (u16le(&cd, p + 28) as usize, u16le(&cd, p + 30) as usize, u16le(&cd, p + 32) as usize);
        let made_by = u16le(&cd, p + 4) >> 8;
        let ext = u32le(&cd, p + 38);
        let at = u32le(&cd, p + 42) as u64;
        let raw = cd.get(p + 46..(p + 46 + nlen).min(cd.len())).unwrap_or(&[]);
        let name = if flags & 0x800 != 0 { String::from_utf8_lossy(raw).into_owned() } else { latin1(raw) };
        p += 46 + nlen + xlen + clen;
        if flags & 1 != 0 {
            return Err("That zip is password-protected. Bob never handles passwords; unpack it yourself.".into());
        }
        if method != 0 && method != 8 {
            return Err(format!("That zip uses a packing method Bob doesn't know ({method})."));
        }
        let link = made_by == 3 && ((ext >> 16) & 0o170000) == 0o120000;
        let safe = safe_entry_name(&name);
        if safe.is_empty() {
            let shown: String = name.encode_utf16().take(80).collect::<Vec<u16>>().iter().copied().map(|u| char::from_u32(u as u32).unwrap_or('\u{fffd}')).collect();
            return Err(format!("That zip has an unsafe name inside (\"{shown}\"): it would land outside the folder. Bob won't unpack it."));
        }
        if usize_ > MAX_FILE {
            return Err("A file in that zip is over 1 GB unpacked, which is more than Bob unpacks.".into());
        }
        if usize_ as f64 > 10e6 && csize > 0 && usize_ as f64 / csize as f64 > MAX_RATIO {
            return Err("That zip unpacks to far more than its size (a \"zip bomb\"). Bob won't unpack it.".into());
        }
        total += usize_;
        list.push(Entry { dir: safe.ends_with('/'), name: safe, method, crc, csize, usize: usize_, at, link });
    }
    if total > MAX_TOTAL {
        return Err("That zip unpacks to more than 4 GB, which is more than Bob unpacks.".into());
    }
    Ok((list, total))
}

/// What an unzip did: files written, their bytes, links skipped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unzipped {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
}

fn plus(p: &Path, more: &str) -> PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(more);
    PathBuf::from(o)
}

fn rm(p: &Path) {
    let _ = match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(_) => Ok(()),
    };
}

/// One entry's bytes, inflated and checked.
fn entry_bytes(f: &mut File, e: &Entry, words: impl Fn(&str) -> String) -> Result<Vec<u8>, String> {
    let mut head = [0u8; 30];
    f.seek(SeekFrom::Start(e.at)).map_err(|x| x.to_string())?;
    f.read_exact(&mut head).map_err(|_| "That zip file is damaged.".to_string())?;
    if u32le(&head, 0) != 0x0403_4b50 {
        return Err("That zip file is damaged.".into());
    }
    let start = e.at + 30 + u16le(&head, 26) as u64 + u16le(&head, 28) as u64;
    let mut comp = Vec::new();
    f.seek(SeekFrom::Start(start)).map_err(|x| x.to_string())?;
    // fs.readSync gives what is there (a short read leaves zeros, which the check below then catches).
    Read::by_ref(f).take(e.csize).read_to_end(&mut comp).map_err(|x| x.to_string())?;
    comp.resize(e.csize as usize, 0);
    let data = if e.method == 8 { miniz_oxide::inflate::decompress_to_vec_with_limit(&comp, (e.usize as usize).max(1)).map_err(|_| words("damaged or bigger than it says"))? } else { comp };
    if data.len() as u64 != e.usize || crc32(&data) != e.crc {
        return Err(words("damaged (its check doesn't match)"));
    }
    Ok(data)
}

/// One entry's bytes, read straight from the zip without unpacking it anywhere (the knowledge library reads books and
/// manuals this way). Links and folders have none.
pub fn read_entry(zip: &Path, e: &Entry) -> Result<Vec<u8>, String> {
    if e.dir || e.link {
        return Ok(Vec::new());
    }
    if e.usize > MAX_FILE {
        return Err(format!("{} is too big", e.name));
    }
    let mut f = File::open(zip).map_err(|x| x.to_string())?;
    entry_bytes(&mut f, e, |why| format!("{} is {why}", e.name))
}

/// unzip: unpacks into `dest`, which must not be there yet (nothing is ever overwritten). It is put together in
/// `<dest>.unpacking` and moved into place whole.
pub fn unzip(zip: &Path, dest: &Path) -> Result<Unzipped, String> {
    if dest.exists() {
        return Err(format!("{} already exists.", crate::js::ps(dest)));
    }
    let (entries, _) = read_list(zip)?;
    let tmp = plus(dest, ".unpacking");
    rm(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut done = Unzipped { files: 0, bytes: 0, skipped: 0 };
    let run = |done: &mut Unzipped| -> Result<(), String> {
        let mut f = File::open(zip).map_err(|e| e.to_string())?;
        let root = crate::js::resolve(&tmp);
        for e in &entries {
            let target = e.name.split('/').filter(|p| !p.is_empty()).fold(root.clone(), |d, p| d.join(p));
            if !target.starts_with(&root) {
                return Err("A file in that zip would land outside the folder.".into());
            }
            if e.dir {
                std::fs::create_dir_all(&target).map_err(|x| x.to_string())?;
                continue;
            }
            if e.link {
                done.skipped += 1;
                continue;
            }
            let data = entry_bytes(&mut f, e, |how| format!("{} in that zip is {how}.", e.name))?;
            if let Some(d) = target.parent() {
                std::fs::create_dir_all(d).map_err(|x| x.to_string())?;
            }
            // flag 'wx': never over a file already there.
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|x| x.to_string())?;
            out.write_all(&data).map_err(|x| x.to_string())?;
            done.files += 1;
            done.bytes += data.len() as u64;
        }
        Ok(())
    };
    match run(&mut done).and_then(|_| std::fs::rename(&tmp, dest).map_err(|e| e.to_string())) {
        Ok(()) => Ok(done),
        Err(e) => {
            rm(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip as zip.js writeZip makes one: each entry deflated when that is smaller, else stored.
    fn make(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, raw) in entries {
            let z = miniz_oxide::deflate::compress_to_vec(raw, 6);
            let (data, method) = if raw.len() > 64 && z.len() < raw.len() { (z, 8u16) } else { (raw.to_vec(), 0u16) };
            let at = out.len() as u32;
            let mut l = vec![];
            l.extend(0x0403_4b50u32.to_le_bytes());
            l.extend(20u16.to_le_bytes());
            l.extend(0x0800u16.to_le_bytes());
            l.extend(method.to_le_bytes());
            l.extend([0u8; 4]);
            l.extend(crc32(raw).to_le_bytes());
            l.extend((data.len() as u32).to_le_bytes());
            l.extend((raw.len() as u32).to_le_bytes());
            l.extend((name.len() as u16).to_le_bytes());
            l.extend(0u16.to_le_bytes());
            out.extend(l);
            out.extend(name.as_bytes());
            out.extend(&data);
            let mut c = vec![];
            c.extend(0x0201_4b50u32.to_le_bytes());
            c.extend(20u16.to_le_bytes());
            c.extend(20u16.to_le_bytes());
            c.extend(0x0800u16.to_le_bytes());
            c.extend(method.to_le_bytes());
            c.extend([0u8; 4]);
            c.extend(crc32(raw).to_le_bytes());
            c.extend((data.len() as u32).to_le_bytes());
            c.extend((raw.len() as u32).to_le_bytes());
            c.extend((name.len() as u16).to_le_bytes());
            c.extend([0u8; 8]);
            c.extend((if name.ends_with('/') { 0x10u32 } else { 0 }).to_le_bytes());
            c.extend(at.to_le_bytes());
            c.extend(name.as_bytes());
            central.push(c);
        }
        let cd_start = out.len() as u32;
        let n = central.len() as u16;
        for c in central {
            out.extend(c);
        }
        let cd_size = out.len() as u32 - cd_start;
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend(n.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend(cd_size.to_le_bytes());
        out.extend(cd_start.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-zip-{tag}-{}", std::process::id()));
        rm(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn crc_is_zlibs() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn names_are_checked_as_zip_js_checks_them() {
        assert_eq!(safe_entry_name("a\\b//c.txt"), "a/b/c.txt");
        assert_eq!(safe_entry_name("dir/"), "dir/");
        for bad in ["", "/etc/passwd", "C:x", "a/../b", "./a", "a:b", "con.txt", "LPT1", "a?b", "a\u{1}b"] {
            assert_eq!(safe_entry_name(bad), "", "{bad:?}");
        }
    }

    #[test]
    fn a_zip_unpacks_stored_and_deflated_files_and_folders() {
        let d = temp("ok");
        let big = "line of text\n".repeat(500);
        std::fs::write(d.join("a.zip"), make(&[("top/", b""), ("top/small.txt", b"hi"), ("top/sub/big.txt", big.as_bytes())])).unwrap();
        let r = unzip(&d.join("a.zip"), &d.join("out")).unwrap();
        assert_eq!(r, Unzipped { files: 2, bytes: 2 + big.len() as u64, skipped: 0 });
        assert_eq!(std::fs::read_to_string(d.join("out/top/small.txt")).unwrap(), "hi");
        assert_eq!(std::fs::read_to_string(d.join("out/top/sub/big.txt")).unwrap(), big);
        assert!(!d.join("out.unpacking").exists());
        // Never over a folder already there.
        assert_eq!(unzip(&d.join("a.zip"), &d.join("out")).unwrap_err(), format!("{} already exists.", d.join("out").to_string_lossy()));
        rm(&d);
    }

    #[test]
    fn damaged_unsafe_and_strange_zips_are_refused_with_nodes_words() {
        let d = temp("bad");
        std::fs::write(d.join("not.zip"), b"hello, not a zip").unwrap();
        assert_eq!(read_list(&d.join("not.zip")).unwrap_err(), "That doesn't look like a zip file.");
        std::fs::write(d.join("slip.zip"), make(&[("../evil.txt", b"x")])).unwrap();
        assert_eq!(read_list(&d.join("slip.zip")).unwrap_err(), "That zip has an unsafe name inside (\"../evil.txt\"): it would land outside the folder. Bob won't unpack it.");
        let mut z = make(&[("f.txt", b"hello")]);
        // The stored bytes changed: its check no longer matches, and nothing is left behind.
        let at = z.windows(5).position(|w| w == b"hello").unwrap();
        z[at] = b'j';
        std::fs::write(d.join("crc.zip"), z).unwrap();
        assert_eq!(unzip(&d.join("crc.zip"), &d.join("o")).unwrap_err(), "f.txt in that zip is damaged (its check doesn't match).");
        assert!(!d.join("o").exists() && !d.join("o.unpacking").exists());
        rm(&d);
    }
}
