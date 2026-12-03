// The ciphers Bob's locked box and passcode lock use (secret-box.js, vault.js, lock.js), as Node's crypto module runs
// them: AES-256-GCM with a 12-byte IV, scrypt for the passcode, and Buffer's base64 and hex readers. Lightsmith has no
// crypto library of its own (no TLS either: web calls go through curl), and these few are small enough to keep here,
// as SHA-1 and SHA-256 are in hash.rs. Checked against Node's own output in the tests below.
//
// Only opening is needed while Node runs (Node writes every sealed value); `seal` exists for the tests and for the
// cut-over. Nothing here prints or logs a key or what it opens.

use crate::hash::sha256;

// ---------------------------------------------------------------- AES-256

const SBOX: [u8; 256] = {
    // The AES S-box, computed at compile time from the field inverse and the affine map.
    let mut s = [0u8; 256];
    let mut p: u8 = 1;
    let mut q: u8 = 1;
    loop {
        // p * 3
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1b } else { 0 };
        // q / 3
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let x = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        s[p as usize] = x ^ 0x63;
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    s
};

fn xtime(b: u8) -> u8 {
    (b << 1) ^ if b & 0x80 != 0 { 0x1b } else { 0 }
}

/// An AES-256 key, expanded.
pub struct Aes256 {
    rk: [[u8; 16]; 15],
}

impl Aes256 {
    pub fn new(key: &[u8; 32]) -> Self {
        let mut w = [[0u8; 4]; 60];
        for i in 0..8 {
            w[i].copy_from_slice(&key[i * 4..i * 4 + 4]);
        }
        let mut rcon: u8 = 1;
        for i in 8..60 {
            let mut t = w[i - 1];
            if i % 8 == 0 {
                t = [SBOX[t[1] as usize] ^ rcon, SBOX[t[2] as usize], SBOX[t[3] as usize], SBOX[t[0] as usize]];
                rcon = xtime(rcon);
            } else if i % 8 == 4 {
                t = [SBOX[t[0] as usize], SBOX[t[1] as usize], SBOX[t[2] as usize], SBOX[t[3] as usize]];
            }
            for j in 0..4 {
                w[i][j] = w[i - 8][j] ^ t[j];
            }
        }
        let mut rk = [[0u8; 16]; 15];
        for (r, k) in rk.iter_mut().enumerate() {
            for c in 0..4 {
                k[c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
            }
        }
        Aes256 { rk }
    }

    pub fn encrypt_block(&self, b: &mut [u8; 16]) {
        let add = |b: &mut [u8; 16], k: &[u8; 16]| b.iter_mut().zip(k).for_each(|(x, y)| *x ^= y);
        add(b, &self.rk[0]);
        for round in 1..15 {
            for x in b.iter_mut() {
                *x = SBOX[*x as usize];
            }
            // ShiftRows (column-major state: byte r + 4c).
            let s = *b;
            for c in 0..4 {
                for r in 0..4 {
                    b[r + 4 * c] = s[r + 4 * ((c + r) % 4)];
                }
            }
            if round != 14 {
                for c in 0..4 {
                    let a = [b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]];
                    let t = a[0] ^ a[1] ^ a[2] ^ a[3];
                    for r in 0..4 {
                        b[4 * c + r] = a[r] ^ t ^ xtime(a[r] ^ a[(r + 1) % 4]);
                    }
                }
            }
            add(b, &self.rk[round]);
        }
    }
}

// ---------------------------------------------------------------- GCM

fn gf_mul(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 == 1 {
            z ^= v;
        }
        v = if v & 1 == 1 { (v >> 1) ^ (0xe1u128 << 120) } else { v >> 1 };
    }
    z
}

fn ghash(h: u128, aad: &[u8], ct: &[u8]) -> u128 {
    let mut y = 0u128;
    let mut feed = |data: &[u8]| {
        for chunk in data.chunks(16) {
            let mut b = [0u8; 16];
            b[..chunk.len()].copy_from_slice(chunk);
            y = gf_mul(y ^ u128::from_be_bytes(b), h);
        }
    };
    feed(aad);
    feed(ct);
    let lens = ((aad.len() as u128 * 8) << 64) | (ct.len() as u128 * 8);
    gf_mul(y ^ lens, h)
}

fn ctr(aes: &Aes256, j0: [u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut counter = u32::from_be_bytes([j0[12], j0[13], j0[14], j0[15]]);
    for chunk in data.chunks(16) {
        counter = counter.wrapping_add(1);
        let mut block = j0;
        block[12..].copy_from_slice(&counter.to_be_bytes());
        aes.encrypt_block(&mut block);
        out.extend(chunk.iter().zip(block.iter()).map(|(a, b)| a ^ b));
    }
    out
}

fn j0_of(iv: &[u8; 12]) -> [u8; 16] {
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(iv);
    j0[15] = 1;
    j0
}

/// AES-256-GCM: (ciphertext, 16-byte tag).
pub fn gcm_seal(key: &[u8; 32], iv: &[u8; 12], aad: &[u8], plain: &[u8]) -> (Vec<u8>, [u8; 16]) {
    let aes = Aes256::new(key);
    let mut h = [0u8; 16];
    aes.encrypt_block(&mut h);
    let j0 = j0_of(iv);
    let ct = ctr(&aes, j0, plain);
    let s = ghash(u128::from_be_bytes(h), aad, &ct);
    let mut ek = j0;
    aes.encrypt_block(&mut ek);
    (ct, (u128::from_be_bytes(ek) ^ s).to_be_bytes())
}

/// AES-256-GCM opened, or None when the tag doesn't match. Node takes a tag of 4, 8 or 12 to 16 bytes and checks that
/// many; so does this.
pub fn gcm_open(key: &[u8; 32], iv: &[u8; 12], aad: &[u8], ct: &[u8], tag: &[u8]) -> Option<Vec<u8>> {
    if !matches!(tag.len(), 4 | 8 | 12..=16) {
        return None;
    }
    let aes = Aes256::new(key);
    let mut h = [0u8; 16];
    aes.encrypt_block(&mut h);
    let j0 = j0_of(iv);
    let s = ghash(u128::from_be_bytes(h), aad, ct);
    let mut ek = j0;
    aes.encrypt_block(&mut ek);
    let want = (u128::from_be_bytes(ek) ^ s).to_be_bytes();
    // Compared in full, whatever matches first.
    let diff = want[..tag.len()].iter().zip(tag).fold(0u8, |d, (a, b)| d | (a ^ b));
    (diff == 0).then(|| ctr(&aes, j0, ct))
}

// ---------------------------------------------------------------- scrypt

/// HMAC-SHA-256 over the parts, one after the other.
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    for p in parts {
        inner.extend_from_slice(p);
    }
    let mut outer: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha256(&inner));
    sha256(&outer)
}

/// PBKDF2-HMAC-SHA256 with one round (all scrypt asks of it).
fn pbkdf2_1(pass: &[u8], salt: &[u8], len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut i: u32 = 1;
    while out.len() < len {
        out.extend_from_slice(&hmac_sha256(pass, &[salt, &i.to_be_bytes()]));
        i += 1;
    }
    out.truncate(len);
    out
}

fn salsa20_8(b: &mut [u32; 16]) {
    let mut x = *b;
    for _ in 0..4 {
        macro_rules! qr {
            ($a:expr, $b:expr, $c:expr, $d:expr) => {
                x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7);
                x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9);
                x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13);
                x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18);
            };
        }
        qr!(0, 4, 8, 12);
        qr!(5, 9, 13, 1);
        qr!(10, 14, 2, 6);
        qr!(15, 3, 7, 11);
        qr!(0, 1, 2, 3);
        qr!(5, 6, 7, 4);
        qr!(10, 11, 8, 9);
        qr!(15, 12, 13, 14);
    }
    for (a, x) in b.iter_mut().zip(x) {
        *a = a.wrapping_add(x);
    }
}

fn block_mix(b: &[u32], r: usize, out: &mut [u32]) {
    let mut x = [0u32; 16];
    x.copy_from_slice(&b[(2 * r - 1) * 16..2 * r * 16]);
    for i in 0..2 * r {
        for (j, v) in x.iter_mut().enumerate() {
            *v ^= b[i * 16 + j];
        }
        salsa20_8(&mut x);
        let at = if i % 2 == 0 { (i / 2) * 16 } else { (r + i / 2) * 16 };
        out[at..at + 16].copy_from_slice(&x);
    }
}

/// scrypt(pass, salt, n, r, p) to `len` bytes (RFC 7914), as crypto.scryptSync gives it.
pub fn scrypt(pass: &[u8], salt: &[u8], n: usize, r: usize, p: usize, len: usize) -> Vec<u8> {
    let words = 32 * r;
    let mut b = pbkdf2_1(pass, salt, p * 128 * r);
    let mut v = vec![0u32; n * words];
    let mut x = vec![0u32; words];
    let mut t = vec![0u32; words];
    for chunk in b.chunks_mut(128 * r) {
        for (i, w) in x.iter_mut().enumerate() {
            *w = u32::from_le_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 0..n {
            v[i * words..(i + 1) * words].copy_from_slice(&x);
            block_mix(&x, r, &mut t);
            std::mem::swap(&mut x, &mut t);
        }
        for _ in 0..n {
            let j = (x[(2 * r - 1) * 16] as usize) & (n - 1);
            for (k, w) in x.iter_mut().enumerate() {
                *w ^= v[j * words + k];
            }
            block_mix(&x, r, &mut t);
            std::mem::swap(&mut x, &mut t);
        }
        for (i, w) in x.iter().enumerate() {
            chunk[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
    }
    let out = pbkdf2_1(pass, &b, len);
    b.iter_mut().for_each(|x| *x = 0);
    out
}

// ---------------------------------------------------------------- Buffer's readers

/// Buffer.from(s, 'base64'): standard and URL-safe letters, anything else skipped, stops at the first "=".
pub fn base64_decode(s: &str) -> Vec<u8> {
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// Buffer.from(s, 'hex'): pairs of hex digits up to the first pair that isn't one.
pub fn hex_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = vec![];
    for pair in b.chunks_exact(2) {
        match (char::from(pair[0]).to_digit(16), char::from(pair[1]).to_digit(16)) {
            (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
            _ => break,
        }
    }
    out
}

// ---------------------------------------------------------------- HKDF, X25519 and the computer's random bytes
//
// Bob-Net's sealed pairing (bob-net-pair.js) agrees a key with X25519, stretches it with HKDF-SHA-256 and seals with
// AES-256-GCM, as Node's crypto module does. X25519 is RFC 7748 written out in sixteen 16-bit limbs (the layout of
// TweetNaCl, which is in the public domain), checked against the RFC's own numbers below.

/// crypto.hkdfSync('sha256', ikm, salt, info, len) (RFC 5869).
pub fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let prk = hmac_sha256(salt, &[ikm]);
    let mut out = Vec::with_capacity(len);
    let mut t: Vec<u8> = vec![];
    let mut i: u8 = 1;
    while out.len() < len {
        t = hmac_sha256(&prk, &[&t, info, &[i]]).to_vec();
        out.extend_from_slice(&t);
        i = i.wrapping_add(1);
    }
    out.truncate(len);
    out
}

type Gf = [i64; 16];

fn car25519(o: &mut Gf) {
    for i in 0..16 {
        o[i] += 1 << 16;
        let c = o[i] >> 16;
        if i < 15 {
            o[i + 1] += c - 1;
        } else {
            o[0] += 38 * (c - 1);
        }
        o[i] -= c << 16;
    }
}

fn sel25519(p: &mut Gf, q: &mut Gf, b: i64) {
    let c = !(b - 1);
    for i in 0..16 {
        let t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

fn pack25519(n: &Gf) -> [u8; 32] {
    let mut t = *n;
    let mut m: Gf = [0; 16];
    car25519(&mut t);
    car25519(&mut t);
    car25519(&mut t);
    for _ in 0..2 {
        m[0] = t[0] - 0xffed;
        for i in 1..15 {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        let b = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        sel25519(&mut t, &mut m, 1 - b);
    }
    let mut o = [0u8; 32];
    for i in 0..16 {
        o[2 * i] = (t[i] & 0xff) as u8;
        o[2 * i + 1] = ((t[i] >> 8) & 0xff) as u8;
    }
    o
}

fn unpack25519(n: &[u8; 32]) -> Gf {
    let mut o: Gf = [0; 16];
    for i in 0..16 {
        o[i] = n[2 * i] as i64 + ((n[2 * i + 1] as i64) << 8);
    }
    o[15] &= 0x7fff;
    o
}

fn fadd(a: &Gf, b: &Gf) -> Gf {
    std::array::from_fn(|i| a[i] + b[i])
}

fn fsub(a: &Gf, b: &Gf) -> Gf {
    std::array::from_fn(|i| a[i] - b[i])
}

fn fmul(a: &Gf, b: &Gf) -> Gf {
    let mut t = [0i64; 31];
    for i in 0..16 {
        for j in 0..16 {
            t[i + j] += a[i] * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38 * t[i + 16];
    }
    let mut o: Gf = std::array::from_fn(|i| t[i]);
    car25519(&mut o);
    car25519(&mut o);
    o
}

fn finv(i: &Gf) -> Gf {
    let mut c = *i;
    for a in (0..=253).rev() {
        c = fmul(&c, &c);
        if a != 2 && a != 4 {
            c = fmul(&c, i);
        }
    }
    c
}

/// X25519(scalar, u) (RFC 7748), or None when the result is all zero (a point of small order: OpenSSL, and so Node's
/// crypto.diffieHellman, refuses it).
pub fn x25519(scalar: &[u8; 32], u: &[u8; 32]) -> Option<[u8; 32]> {
    let mut z = *scalar;
    z[31] = (z[31] & 127) | 64;
    z[0] &= 248;
    let x = unpack25519(u);
    let mut a: Gf = [0; 16];
    let mut b = x;
    let mut c: Gf = [0; 16];
    let mut d: Gf = [0; 16];
    a[0] = 1;
    d[0] = 1;
    let k121665: Gf = [0xdb41, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for i in (0..=254).rev() {
        let r = ((z[i >> 3] >> (i & 7)) & 1) as i64;
        sel25519(&mut a, &mut b, r);
        sel25519(&mut c, &mut d, r);
        let mut e = fadd(&a, &c);
        a = fsub(&a, &c);
        c = fadd(&b, &d);
        b = fsub(&b, &d);
        d = fmul(&e, &e);
        let f = fmul(&a, &a);
        a = fmul(&c, &a);
        c = fmul(&b, &e);
        e = fadd(&a, &c);
        a = fsub(&a, &c);
        b = fmul(&a, &a);
        c = fsub(&d, &f);
        a = fmul(&c, &k121665);
        a = fadd(&a, &d);
        c = fmul(&c, &a);
        a = fmul(&d, &f);
        d = fmul(&b, &x);
        b = fmul(&e, &e);
        sel25519(&mut a, &mut b, r);
        sel25519(&mut c, &mut d, r);
    }
    let out = pack25519(&fmul(&a, &finv(&c)));
    z.iter_mut().for_each(|v| *v = 0);
    (out != [0u8; 32]).then_some(out)
}

/// X25519's public key for a private one (the base point 9).
pub fn x25519_public(scalar: &[u8; 32]) -> [u8; 32] {
    let mut nine = [0u8; 32];
    nine[0] = 9;
    x25519(scalar, &nine).unwrap_or([0u8; 32])
}

/// crypto.randomBytes: bytes from the computer's own random source (/dev/urandom, or BCryptGenRandom on Windows).
/// Pairing keys, link keys and tokens come from here, never from a hasher's seed.
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n];
    os_random(&mut out);
    out
}

#[cfg(unix)]
fn os_random(buf: &mut [u8]) {
    use std::io::Read;
    let ok = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(buf)).is_ok();
    assert!(ok, "the computer's random source can't be read");
}

#[cfg(windows)]
fn os_random(buf: &mut [u8]) {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    for part in buf.chunks_mut(1 << 20) {
        // SAFETY: the buffer is valid for its whole length, and the system RNG flag needs no algorithm handle.
        let st = unsafe { BCryptGenRandom(std::ptr::null_mut(), part.as_mut_ptr(), part.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        assert!(st >= 0, "the computer's random source can't be read");
    }
}

/// crypto.randomBytes(n).toString('hex').
pub fn random_hex(n: usize) -> String {
    random_bytes(n).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn x25519_matches_rfc_7748() {
        let h = |s: &str| -> [u8; 32] { hex_decode(s).try_into().unwrap() };
        let a = h("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let b = h("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
        assert_eq!(hex(&x25519_public(&a)), "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        assert_eq!(hex(&x25519_public(&b)), "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        let shared = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
        assert_eq!(hex(&x25519(&a, &x25519_public(&b)).unwrap()), shared);
        assert_eq!(hex(&x25519(&b, &x25519_public(&a)).unwrap()), shared);
        assert_eq!(x25519(&a, &[0u8; 32]), None, "a point of small order is refused");
    }

    #[test]
    fn hkdf_matches_rfc_5869() {
        let okm = hkdf_sha256(&[0x0b; 22], &hex_decode("000102030405060708090a0b0c"), &hex_decode("f0f1f2f3f4f5f6f7f8f9"), 42);
        assert_eq!(hex(&okm), "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
    }

    #[test]
    fn random_bytes_differ() {
        assert_eq!(random_hex(16).len(), 32);
        assert_ne!(random_bytes(32), random_bytes(32));
    }

    #[test]
    fn aes_256_matches_fips_197() {
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let mut b: [u8; 16] = std::array::from_fn(|i| (i as u8) * 0x11);
        Aes256::new(&key).encrypt_block(&mut b);
        assert_eq!(hex(&b), "8ea2b7ca516745bfeafc49904b496089");
    }

    #[test]
    fn gcm_matches_nodes_aes_256_gcm() {
        // From Node 22: crypto.createCipheriv('aes-256-gcm', key, iv) with setAAD, made-up key and words.
        let key: [u8; 32] = std::array::from_fn(|i| (i * 7 + 3) as u8);
        let iv: [u8; 12] = std::array::from_fn(|i| (100 + i) as u8);
        let (ct, tag) = gcm_seal(&key, &iv, b"bob secret box", b"made-up words for a test, longer than one block");
        assert_eq!(hex(&ct), "241131d315f50edab5c13a0c20ae94fe24240515912c61c52dbdcdeacc2db81c265ba39dbc3c15143826b6e93e1eba");
        assert_eq!(hex(&tag), "0b90063686591b7d8c848ea0be3c39e1");
        assert_eq!(gcm_open(&key, &iv, b"bob secret box", &ct, &tag).unwrap(), b"made-up words for a test, longer than one block");
        assert!(gcm_open(&key, &iv, b"other", &ct, &tag).is_none());
        assert_eq!(gcm_open(&key, &iv, b"bob secret box", &ct, &tag[..12]).unwrap().len(), ct.len(), "a shorter tag checks its own length");
        assert!(gcm_open(&key, &iv, b"bob secret box", &ct, &tag[..5]).is_none());
        let (ct, tag) = gcm_seal(&key, &iv, b"", b"");
        assert!(ct.is_empty());
        assert_eq!(hex(&tag), "86e0cdf6ddfc58175f5dd3adf263e73c");
    }

    #[test]
    fn scrypt_matches_rfc_7914_and_node() {
        assert_eq!(hex(&scrypt(b"password", b"NaCl", 1024, 8, 16, 64)), "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b3731622eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640");
        // lock.js kek: scrypt(passcode, salt, 32, { N: 2**14, r: 8, p: 1 }), from Node 22 with a made-up passcode.
        assert_eq!(hex(&scrypt("test passcode é".as_bytes(), &[9u8; 16], 1 << 14, 8, 1, 32)), "cc43aae7fdbff69ad90ee3282c419649a25808b39dcc1655559fefeb6360cf3e");
    }

    #[test]
    fn buffers_read_base64_and_hex_as_node_does() {
        assert_eq!(base64_decode("aGVsbG8="), b"hello");
        assert_eq!(base64_decode("aGVs\nbG8"), b"hello");
        assert_eq!(base64_decode("_-8="), vec![0xff, 0xef]);
        assert_eq!(base64_decode("aGVsbG8=aGk="), b"hello");
        assert_eq!(hex_decode("0aFfzz12"), vec![0x0a, 0xff]);
        assert_eq!(hex_decode("abc"), vec![0xab]);
    }
}
