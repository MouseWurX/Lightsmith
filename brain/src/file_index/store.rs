// The index kept on disk between starts (file-index.bin in Bob's data folder), so a restart answers at once and the
// next walk only lists folders that changed. Our own small format: a header, the roots, then one record per row.
// Written beside and renamed over, so a crash never leaves half a file.

use super::index::{Builder, Index};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"LSFIDX01";

fn put_u32(w: &mut impl Write, v: u32) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}

pub fn save(ix: &Index, path: &Path) -> io::Result<()> {
    let tmp = path.with_extension(format!("bin.{}.tmp", std::process::id()));
    {
        let mut w = io::BufWriter::new(std::fs::File::create(&tmp)?);
        w.write_all(MAGIC)?;
        w.write_all(&ix.built_at.to_le_bytes())?;
        put_u32(&mut w, ix.roots.len() as u32)?;
        for r in &ix.roots {
            let s = r.to_string_lossy();
            put_u32(&mut w, s.len() as u32)?;
            w.write_all(s.as_bytes())?;
        }
        put_u32(&mut w, ix.len() as u32)?;
        for id in 0..ix.len() as u32 {
            let e = ix.entry(id);
            let name = ix.name(id);
            put_u32(&mut w, e.parent)?;
            w.write_all(&[u8::from(e.dir)])?;
            w.write_all(&e.size.to_le_bytes())?;
            w.write_all(&e.mtime.to_le_bytes())?;
            w.write_all(&(name.len() as u16).to_le_bytes())?;
            w.write_all(name.as_bytes())?;
        }
        w.flush()?;
    }
    std::fs::rename(&tmp, path)
}

struct R<T: Read>(T);

impl<T: Read> R<T> {
    fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0u8; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }
    fn text(&mut self, len: usize) -> io::Result<String> {
        let mut b = vec![0u8; len];
        self.0.read_exact(&mut b)?;
        String::from_utf8(b).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
    }
}

/// The saved index, if the file is there, whole, and of this format.
pub fn load(path: &Path) -> Option<Index> {
    let f = std::fs::File::open(path).ok()?;
    read(io::BufReader::new(f)).ok()
}

fn read(r: impl Read) -> io::Result<Index> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let mut r = R(r);
    if &r.bytes::<8>()? != MAGIC {
        return Err(bad());
    }
    let built_at = i64::from_le_bytes(r.bytes()?);
    let nroots = r.u32()? as usize;
    if nroots > 10_000 {
        return Err(bad());
    }
    let mut roots = Vec::with_capacity(nroots);
    for _ in 0..nroots {
        let len = r.u32()? as usize;
        if len > 1 << 16 {
            return Err(bad());
        }
        roots.push(PathBuf::from(r.text(len)?));
    }
    let n = r.u32()?;
    let mut b = Builder::new(roots);
    for i in 0..n {
        let parent = r.u32()?;
        if parent != super::index::NONE && parent >= i {
            return Err(bad());
        }
        let dir = r.bytes::<1>()?[0] != 0;
        let size = u64::from_le_bytes(r.bytes()?);
        let mtime = i64::from_le_bytes(r.bytes()?);
        let len = u16::from_le_bytes(r.bytes()?) as usize;
        let name = r.text(len)?;
        b.push(parent, &name, dir, size, mtime);
    }
    Ok(b.finish(built_at))
}

#[cfg(test)]
mod tests {
    use super::super::index::NONE;
    use super::*;

    #[test]
    fn saves_and_loads_the_same_index() {
        let dir = std::env::temp_dir().join(format!("lsfi-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = Builder::new(vec![PathBuf::from("/r")]);
        let root = b.push(NONE, "/r", true, 0, 7);
        let d = b.push(root, "Fotos été", true, 0, 8);
        b.push(d, "plage.jpg", false, 12345, 9);
        let ix = b.finish(42);
        let file = dir.join("file-index.bin");
        save(&ix, &file).unwrap();
        let back = load(&file).unwrap();
        assert_eq!((back.len(), back.built_at, back.roots.clone()), (3, 42, vec![PathBuf::from("/r")]));
        assert_eq!(back.path(2), PathBuf::from("/r/Fotos été/plage.jpg"));
        assert_eq!((back.entry(2).size, back.entry(2).mtime, back.entry(1).dir), (12345, 9, true));
        // A cut-off file is not loaded.
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() - 3]).unwrap();
        assert!(load(&file).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
