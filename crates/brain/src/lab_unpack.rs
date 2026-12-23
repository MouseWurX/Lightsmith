// Reading the small weight types back into numbers: IQ1_S, IQ1_M, IQ2_XXS, IQ2_XS, IQ2_S, IQ3_XXS, IQ3_S, MXFP4, Q1_0
// and Q2_0. Ported from llama.cpp's dequantize_row_* (ggml/src/ggml-quants.c, MIT, The ggml authors) and checked on
// bytes it packed itself (tests/golden/moe-dequant-ref2.json). lab_watch.rs `unpack_row` calls it for these types and
// reads the larger ones itself.

use crate::lab_watch::hb;

/// llama.cpp's grids one after another (ggml-common.h): iq2xxs 256x8, iq2xs 512x8, iq2s 1024x8, iq3xxs 256x4,
/// iq3s 512x4, iq1s 2048x8 (signed).
static GRIDS: &[u8] = include_bytes!("../data/lab/ggml-grids.bin");
const XXS2: usize = 0;
const XS2: usize = 256 * 8;
const S2: usize = XS2 + 512 * 8;
const XXS3: usize = S2 + 1024 * 8;
const S3: usize = XXS3 + 256 * 4;
const S1: usize = S3 + 512 * 4;

const FP4: [f32; 16] = [0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 0.0, -1.0, -2.0, -3.0, -4.0, -6.0, -8.0, -12.0];

/// Seven signs, and an eighth that makes the number of minus signs even.
fn signs7(s: u32) -> u8 {
    let s = (s & 127) as u8;
    s | ((s.count_ones() as u8 & 1) << 7)
}

/// N numbers of a grid, each times `d`, with their signs.
fn put(y: &mut [f32], grid: usize, d: f32, signs: u8) {
    for (j, v) in y.iter_mut().enumerate() {
        let x = d * GRIDS[grid + j] as f32;
        *v = if signs >> j & 1 == 1 { -x } else { x };
    }
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// One block's numbers.
pub(crate) fn unpack(t: u32, b: &[u8], y: &mut [f32]) {
    let half = |s: u8| 0.5 + s as f32;
    match t {
        // IQ2_XXS
        16 => {
            let d = hb(b, 0);
            for i in 0..8 {
                let (q, s) = (&b[2 + 8 * i..], u32_at(b, 6 + 8 * i));
                let db = d * half((s >> 28) as u8) * 0.25;
                for l in 0..4 {
                    put(&mut y[32 * i + 8 * l..][..8], XXS2 + 8 * q[l] as usize, db, signs7(s >> (7 * l)));
                }
            }
        }
        // IQ2_XS
        17 => {
            let d = hb(b, 0);
            for k in 0..32 {
                let (q, s) = (u16_at(b, 2 + 2 * k), b[66 + k / 4]);
                let db = d * half(if k % 4 < 2 { s & 15 } else { s >> 4 }) * 0.25;
                put(&mut y[8 * k..][..8], XS2 + 8 * (q & 511) as usize, db, signs7((q >> 9) as u32));
            }
        }
        // IQ2_S
        22 => {
            let d = hb(b, 0);
            for k in 0..32 {
                let (high, s) = (b[66 + k / 4] as usize, b[74 + k / 4]);
                let db = d * half(if k % 4 < 2 { s & 15 } else { s >> 4 }) * 0.25;
                put(&mut y[8 * k..][..8], S2 + 8 * (b[2 + k] as usize | (high << (8 - 2 * (k % 4)) & 0x300)), db, b[34 + k]);
            }
        }
        // IQ3_XXS
        18 => {
            let d = hb(b, 0);
            for i in 0..8 {
                let s = u32_at(b, 66 + 4 * i);
                let db = d * half((s >> 28) as u8) * 0.5;
                for l in 0..4 {
                    let signs = signs7(s >> (7 * l));
                    for h in 0..2 {
                        put(&mut y[32 * i + 8 * l + 4 * h..][..4], XXS3 + 4 * b[2 + 8 * i + 2 * l + h] as usize, db, signs >> (4 * h));
                    }
                }
            }
        }
        // IQ3_S
        21 => {
            let d = hb(b, 0);
            for k in 0..64 {
                let (high, s) = (b[66 + k / 8] as usize, b[106 + k / 16]);
                let db = d * (1 + 2 * if k % 16 < 8 { s & 15 } else { s >> 4 }) as f32;
                put(&mut y[4 * k..][..4], S3 + 4 * (b[2 + k] as usize | (high >> (k % 8) & 1) << 8), db, b[74 + k / 2] >> (4 * (k % 2)));
            }
        }
        // IQ1_S
        19 => {
            let d = hb(b, 0);
            for k in 0..32 {
                let h = u16_at(b, 34 + 2 * (k / 4));
                one(&mut y[8 * k..][..8], b[2 + k] as usize | ((h >> (3 * (k % 4)) & 7) as usize) << 8, d * (2 * (h >> 12 & 7) + 1) as f32, h & 0x8000 != 0);
            }
        }
        // IQ1_M: the block's scale is spread over the top four bits of the small scales.
        29 => {
            let sc = [0, 1, 2, 3].map(|i| u16_at(b, 48 + 2 * i));
            let bits = sc[0] >> 12 | (sc[1] >> 8 & 0x00f0) | (sc[2] >> 4 & 0x0f00) | (sc[3] & 0xf000);
            let d = hb(&bits.to_le_bytes(), 0);
            for k in 0..32 {
                let h = b[32 + k / 2] >> (4 * (k % 2));
                let small = sc[k / 8] >> (6 * (k / 4 % 2) + 3 * (k % 4 / 2)) & 7;
                one(&mut y[8 * k..][..8], b[k] as usize | ((h & 7) as usize) << 8, d * (2 * small + 1) as f32, h & 8 != 0);
            }
        }
        // MXFP4: one power of two for 32 numbers.
        39 => {
            let e = b[0] as u32;
            let d = f32::from_bits(if e < 2 { 0x0020_0000 << e } else { (e - 1) << 23 });
            for j in 0..16 {
                y[j] = d * FP4[(b[1 + j] & 15) as usize];
                y[j + 16] = d * FP4[(b[1 + j] >> 4) as usize];
            }
        }
        // Q1_0
        41 => {
            let d = hb(b, 0);
            for (j, v) in y[..128].iter_mut().enumerate() {
                *v = if b[2 + j / 8] >> (j % 8) & 1 == 1 { d } else { -d };
            }
        }
        // Q2_0
        42 => {
            let d = hb(b, 0);
            for (j, v) in y[..64].iter_mut().enumerate() {
                *v = ((b[2 + j / 4] >> (2 * (j % 4)) & 3) as f32 - 1.0) * d;
            }
        }
        _ => {}
    }
}

/// Eight numbers of the one-bit grid, moved an eighth up or down.
fn one(y: &mut [f32], grid: usize, d: f32, down: bool) {
    for (j, v) in y.iter_mut().enumerate() {
        *v = d * (GRIDS[S1 + 8 * grid + j] as i8 as f32 + if down { -0.125 } else { 0.125 });
    }
}
