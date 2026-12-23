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

// ---------------------------------------------------------------- writing (zip.js collect, writeZip)

/// One thing to put in a zip (zip.js collect): its file, its name inside (forward slashes; a folder ends in /), its
/// size, and its change time in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct ZipIn {
    pub abs: PathBuf,
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: f64,
    /// Bytes to put in instead of the file's own (a backup's list, or a file with its secrets blanked).
    pub data: Option<Vec<u8>>,
}

fn mtime_ms(m: &std::fs::Metadata) -> f64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_millis() as f64)
}

/// zip.js collect: every file under the given paths, named relative to `base`. Links are left out, and so is anything
/// `skip` names (and what is under it). An empty folder is kept as a folder entry. Folders are read in name order, as
/// Node's readdirSync gives them.
pub fn collect(paths: &[PathBuf], base: &Path, skip: &dyn Fn(&Path) -> bool) -> Vec<ZipIn> {
    fn walk(abs: &Path, base: &Path, skip: &dyn Fn(&Path) -> bool, out: &mut Vec<ZipIn>) {
        if skip(abs) {
            return;
        }
        let Ok(st) = std::fs::symlink_metadata(abs) else { return };
        if st.file_type().is_symlink() {
            return;
        }
        let rel = abs.strip_prefix(base).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_else(|_| abs.to_string_lossy().into_owned());
        if st.is_dir() {
            let mut kids: Vec<String> = std::fs::read_dir(abs).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
            kids.sort();
            if kids.is_empty() {
                out.push(ZipIn { abs: abs.to_path_buf(), name: format!("{rel}/"), dir: true, size: 0, mtime: mtime_ms(&st), data: None });
            }
            for k in kids {
                walk(&abs.join(k), base, skip, out);
            }
        } else if st.is_file() {
            out.push(ZipIn { abs: abs.to_path_buf(), name: rel, dir: false, size: st.len(), mtime: mtime_ms(&st), data: None });
        }
    }
    let mut out = Vec::new();
    for p in paths {
        walk(&crate::js::resolve(p), base, skip, &mut out);
    }
    out
}

/// zip.js dosTime: the local time (`offset_min` from UTC, the computer's own) as a zip writes it.
pub fn dos_time(ms: f64, offset_min: i64) -> (u16, u16) {
    let iso = crate::js::iso_time(ms + offset_min as f64 * 60_000.0);
    let n = |a: usize, b: usize| iso.get(a..b).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    let (y, mo, d, h, mi, se) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    (((h << 11) | (mi << 5) | (se / 2)) as u16, (((y.max(1980) - 1980) << 9) | (mo << 5) | d) as u16)
}

/// zip.js writeZip: the entries into a new zip, through a .part file, never over one that is there. An entry over 64
/// bytes is deflated (level 6) when that makes it smaller, as Node does; miniz_oxide's deflate is not zlib's byte for
/// byte, so such an entry can differ in size from Bob's while holding the same file. Err is Node's words.
pub fn write_zip(zip: &Path, entries: &[ZipIn], offset_min: &dyn Fn(i64) -> i64) -> Result<(), String> {
    if zip.exists() {
        return Err(format!("{} already exists.", zip.display()));
    }
    let total: u64 = entries.iter().map(|e| e.size).sum();
    if total > 2 * 1024 * 1024 * 1024 {
        return Err("That is more than 2 GB, which is too big for Bob's zip maker.".into());
    }
    if entries.len() > MAX_ENTRIES {
        return Err(format!("That is more than {MAX_ENTRIES} files."));
    }
    let tmp = plus(zip, ".part");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| e.to_string())?;
    let res = (|| -> Result<(), String> {
        let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        let mut offset: u32 = 0;
        let mut central: Vec<u8> = Vec::new();
        for e in entries {
            let nb = e.name.as_bytes();
            let raw = match &e.data {
                Some(d) => d.clone(),
                None if e.dir => Vec::new(),
                None => std::fs::read(&e.abs).map_err(|x| x.to_string())?,
            };
            let crc = if e.dir { 0 } else { crc32(&raw) };
            let (mut data, mut method) = (raw.clone(), 0u16);
            if !e.dir && raw.len() > 64 {
                let z = miniz_oxide::deflate::compress_to_vec(&raw, 6);
                if z.len() < raw.len() {
                    data = z;
                    method = 8;
                }
            }
            let (t, day) = dos_time(e.mtime, offset_min(e.mtime as i64));
            let mut local = Vec::with_capacity(30 + nb.len());
            le32(&mut local, 0x0403_4b50);
            for x in [20u16, 0x0800, method, t, day] {
                le16(&mut local, x);
            }
            for x in [crc, data.len() as u32, raw.len() as u32] {
                le32(&mut local, x);
            }
            le16(&mut local, nb.len() as u16);
            le16(&mut local, 0);
            local.extend_from_slice(nb);
            let at = offset;
            f.write_all(&local).and_then(|_| f.write_all(&data)).map_err(|x| x.to_string())?;
            offset += (local.len() + data.len()) as u32;
            le32(&mut central, 0x0201_4b50);
            for x in [20u16, 20, 0x0800, method, t, day] {
                le16(&mut central, x);
            }
            for x in [crc, data.len() as u32, raw.len() as u32] {
                le32(&mut central, x);
            }
            for x in [nb.len() as u16, 0, 0, 0, 0] {
                le16(&mut central, x);
            }
            le32(&mut central, if e.dir { 0x10 } else { 0 });
            le32(&mut central, at);
            central.extend_from_slice(nb);
        }
        let mut end = Vec::with_capacity(22);
        le32(&mut end, 0x0605_4b50);
        for x in [0u16, 0, entries.len() as u16, entries.len() as u16] {
            le16(&mut end, x);
        }
        le32(&mut end, central.len() as u32);
        le32(&mut end, offset);
        le16(&mut end, 0);
        f.write_all(&central).and_then(|_| f.write_all(&end)).map_err(|x| x.to_string())?;
        Ok(())
    })();
    drop(f);
    match res {
        Ok(()) => std::fs::rename(&tmp, zip).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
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

    #[test]
    fn a_zip_written_reads_back_and_unzips() {
        let d = std::env::temp_dir().join(format!("ls-zipw-{}", std::process::id()));
        rm(&d);
        std::fs::create_dir_all(d.join("Pics").join("empty")).unwrap();
        std::fs::write(d.join("Pics").join("a.txt"), "small").unwrap();
        std::fs::write(d.join("Pics").join("b.txt"), "x".repeat(500)).unwrap();
        let list = collect(&[d.join("Pics")], &d, &|_| false);
        assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Pics/a.txt", "Pics/b.txt", "Pics/empty/"]);
        write_zip(&d.join("p.zip"), &list, &|_| 0).unwrap();
        assert!(write_zip(&d.join("p.zip"), &list, &|_| 0).unwrap_err().ends_with("already exists."));
        let (entries, total) = read_list(&d.join("p.zip")).unwrap();
        assert_eq!((entries.len(), total, entries[1].method), (3, 505, 8));
        unzip(&d.join("p.zip"), &d.join("out")).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("out").join("Pics").join("b.txt")).unwrap(), "x".repeat(500));
        assert!(d.join("out").join("Pics").join("empty").is_dir());
        assert_eq!(dos_time(0.0, 0), (0, 33));
        rm(&d);
    }
}
