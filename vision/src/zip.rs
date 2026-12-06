//! Reads one file out of a zip archive (Cactus publishes its engine library inside a Python wheel). Only what wheels
//! use: stored or deflated members, no encryption, no zip64.

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// The bytes of member `name`, at most `max` long once unpacked.
pub fn member(zip: &[u8], name: &str, max: usize) -> Result<Vec<u8>, String> {
    let bad = || "the engine archive is damaged".to_string();
    // End of central directory: signature 0x06054b50, within the last 64 KiB + 22 bytes.
    let from = zip.len().saturating_sub(65_557);
    let eocd = (from..zip.len().saturating_sub(21)).rev().find(|&i| u32_at(zip, i) == Some(0x0605_4b50)).ok_or_else(bad)?;
    let count = u16_at(zip, eocd + 10).ok_or_else(bad)? as usize;
    let mut at = u32_at(zip, eocd + 16).ok_or_else(bad)? as usize;
    for _ in 0..count {
        if u32_at(zip, at) != Some(0x0201_4b50) {
            return Err(bad());
        }
        let method = u16_at(zip, at + 10).ok_or_else(bad)?;
        let packed = u32_at(zip, at + 20).ok_or_else(bad)? as usize;
        let size = u32_at(zip, at + 24).ok_or_else(bad)? as usize;
        let name_len = u16_at(zip, at + 28).ok_or_else(bad)? as usize;
        let extra_len = u16_at(zip, at + 30).ok_or_else(bad)? as usize;
        let note_len = u16_at(zip, at + 32).ok_or_else(bad)? as usize;
        let local = u32_at(zip, at + 42).ok_or_else(bad)? as usize;
        let this = zip.get(at + 46..at + 46 + name_len).ok_or_else(bad)?;
        if this == name.as_bytes() {
            if size > max {
                return Err(format!("{name} in the engine archive is bigger than expected"));
            }
            if u32_at(zip, local) != Some(0x0403_4b50) {
                return Err(bad());
            }
            let start = local + 30 + u16_at(zip, local + 26).ok_or_else(bad)? as usize + u16_at(zip, local + 28).ok_or_else(bad)? as usize;
            let data = zip.get(start..start + packed).ok_or_else(bad)?;
            let out = match method {
                0 => data.to_vec(),
                8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, max).map_err(|_| bad())?,
                m => return Err(format!("the engine archive packs {name} in a way Lightsmith can't read (method {m})")),
            };
            if out.len() != size {
                return Err(bad());
            }
            return Ok(out);
        }
        at += 46 + name_len + extra_len + note_len;
    }
    Err(format!("the engine archive has no {name}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::member;

    /// A one-member zip, deflated, as wheels are packed.
    pub fn one_member_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 6);
        let crc = 0u32; // not checked by the reader; sha256 of the whole archive guards it
        let mut z = Vec::new();
        let local = z.len() as u32;
        z.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        z.extend_from_slice(&[20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&crc.to_le_bytes());
        z.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(&packed);
        let central = z.len() as u32;
        z.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        z.extend_from_slice(&[20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&crc.to_le_bytes());
        z.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0; 12]);
        z.extend_from_slice(&local.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        let central_len = z.len() as u32 - central;
        z.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend_from_slice(&central_len.to_le_bytes());
        z.extend_from_slice(&central.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z
    }

    #[test]
    fn reads_a_deflated_member() {
        let data = b"engine engine engine engine".repeat(100);
        let z = one_member_zip("cactus/libcactus.dll", &data);
        assert_eq!(member(&z, "cactus/libcactus.dll", 1 << 20).unwrap(), data);
        assert!(member(&z, "cactus/other.dll", 1 << 20).unwrap_err().contains("has no"));
        assert!(member(&z, "cactus/libcactus.dll", 10).is_err());
        assert!(member(&z[..z.len() - 5], "cactus/libcactus.dll", 1 << 20).is_err());
    }
}
