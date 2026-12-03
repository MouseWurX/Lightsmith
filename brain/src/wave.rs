// A song's shape for its player in the chat (wave.js wavePeaks): the bars of a .wav file, read from small pieces of
// it. Plain PCM (8, 16, 24 or 32 bit) and float (32 or 64 bit) WAV files, WAVE_FORMAT_EXTENSIBLE included; anything
// else gets no bars. Node keeps each answer in memory until the file changes; Rust reads it again (the same answer).

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const WINDOWS: u64 = 4;
const WINDOW_FRAMES: u64 = 512;

/// wave.js wavInfo: the format and where the samples are.
#[derive(Debug, Clone, PartialEq)]
pub struct WavInfo {
    pub format: u16,
    pub channels: u16,
    pub rate: u32,
    pub align: u16,
    pub bits: u16,
    pub offset: u64,
    pub size: u64,
    pub frames: u64,
    pub seconds: f64,
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// wave.js wavInfo, on the file's first 64 KB (`head`) and its size.
pub fn wav_info(head: &[u8], file_size: u64) -> Option<WavInfo> {
    if head.len() < 12 || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return None;
    }
    let mut pos: u64 = 12;
    let mut fmt: Option<(u16, u16, u32, u16, u16)> = None;
    let mut data: Option<(u64, u64)> = None;
    let len = head.len() as u64;
    while pos + 8 <= len {
        let p = pos as usize;
        let id = &head[p..p + 4];
        let size = u32le(head, p + 4) as u64;
        let body = pos + 8;
        let bu = body as usize;
        if id == b"fmt " && body + 16 <= len {
            let mut format = u16le(head, bu);
            let (channels, rate, align, bits) = (u16le(head, bu + 2), u32le(head, bu + 4), u16le(head, bu + 12), u16le(head, bu + 14));
            if format == 0xfffe && size >= 26 && body + 26 <= len {
                format = u16le(head, bu + 24);
            }
            fmt = Some((format, channels, rate, align, bits));
        } else if id == b"data" {
            // A file written while streaming can carry 0 or 0xFFFFFFFF here: the samples then run to the end.
            let left = file_size.saturating_sub(body);
            data = Some((body, if size == 0 || size == 0xffff_ffff || size > left { left } else { size }));
            break;
        }
        pos = body + size + (size % 2);
    }
    let (format, channels, rate, align, bits) = fmt?;
    let (offset, size) = data?;
    if channels == 0 || rate == 0 || align == 0 {
        return None;
    }
    let ok = (format == 1 && [8, 16, 24, 32].contains(&bits)) || (format == 3 && [32, 64].contains(&bits));
    if !ok || (align as f64) < (bits as f64 / 8.0) * channels as f64 {
        return None;
    }
    let frames = size / align as u64;
    Some(WavInfo { format, channels, rate, align, bits, offset, size, frames, seconds: frames as f64 / rate as f64 })
}

fn sample(info: &WavInfo, b: &[u8], o: usize) -> f64 {
    match (info.format, info.bits) {
        (3, 64) => f64::from_le_bytes(b[o..o + 8].try_into().unwrap()),
        (3, _) => f32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64,
        (_, 8) => (b[o] as f64 - 128.0) / 128.0,
        (_, 16) => i16::from_le_bytes([b[o], b[o + 1]]) as f64 / 32768.0,
        (_, 24) => (((b[o] as i32) | (b[o + 1] as i32) << 8 | (b[o + 2] as i32) << 16) << 8 >> 8) as f64 / 8_388_608.0,
        _ => i32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64 / 2_147_483_648.0,
    }
}

/// Math.round for the bars' numbers.
fn round_to(v: f64, places: f64) -> f64 {
    crate::js::round(v * places) / places
}

/// wave.js wavePeaks: (seconds, peaks), both None when the file can't be read. `n` is the bars asked for (Number(n),
/// 96 when missing, kept within 16 and 240).
pub fn wave_peaks(file: &Path, n: f64) -> (Option<f64>, Option<Vec<f64>>) {
    let n = if n == 0.0 || n.is_nan() { 96.0 } else { n };
    let n = 16f64.max(240f64.min(crate::js::round(n))) as u64;
    let Ok(st) = std::fs::metadata(file) else { return (None, None) };
    let Ok(mut f) = std::fs::File::open(file) else { return (None, None) };
    let mut head = vec![0u8; st.len().min(65536) as usize];
    if read_at(&mut f, &mut head, 0).is_none() {
        return (None, None);
    }
    let Some(info) = wav_info(&head, st.len()) else { return (None, None) };
    if info.frames == 0 {
        return (None, None);
    }
    let step = (info.bits / 8) as usize;
    let align = info.align as u64;
    let mut buf = vec![0u8; (WINDOW_FRAMES * align) as usize];
    let mut raw = Vec::with_capacity(n as usize);
    for i in 0..n {
        let from = i * info.frames / n;
        let to = (i + 1) * info.frames / n;
        let span = 1.max(to as i64 - from as i64) as u64;
        let mut peak = 0f64;
        for w in 0..WINDOWS {
            let start = from + w * span / WINDOWS;
            let count = (WINDOW_FRAMES as i64).min(to as i64 - start as i64).min(info.frames as i64 - start as i64);
            if count <= 0 {
                continue;
            }
            let want = (count as u64 * align) as usize;
            let Some(got) = read_at(&mut f, &mut buf[..want], info.offset + start * align) else { return (None, None) };
            let frames = got / align as usize;
            for fr in 0..frames {
                for c in 0..info.channels as usize {
                    let v = sample(&info, &buf, fr * align as usize + c * step).abs();
                    if v > peak && v.is_finite() {
                        peak = v;
                    }
                }
            }
        }
        raw.push(peak.min(1.0));
    }
    let top = raw.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let peaks = raw.iter().map(|v| if top > 0.0005 { round_to(0.04f64.max(v / top), 100.0) } else { 0.04 }).collect();
    (Some(round_to(info.seconds, 10.0)), Some(peaks))
}

/// fs.readSync at a position: the bytes read (fewer at the end of the file).
fn read_at(f: &mut std::fs::File, buf: &mut [u8], at: u64) -> Option<usize> {
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut got = 0;
    while got < buf.len() {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(_) => return None,
        }
    }
    Some(got)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(format: u16, bits: u16, channels: u16, samples: &[u8], data_size: Option<u32>) -> Vec<u8> {
        let align = channels * bits / 8;
        let mut v = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        v.extend(16u32.to_le_bytes());
        v.extend(format.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(8000u32.to_le_bytes());
        v.extend((8000u32 * align as u32).to_le_bytes());
        v.extend(align.to_le_bytes());
        v.extend(bits.to_le_bytes());
        v.extend(b"data");
        v.extend(data_size.unwrap_or(samples.len() as u32).to_le_bytes());
        v.extend(samples);
        v
    }

    #[test]
    fn a_wav_header_is_read_as_wave_js_reads_it() {
        let w = wav(1, 16, 2, &[0; 400], None);
        let i = wav_info(&w, w.len() as u64).unwrap();
        assert_eq!((i.format, i.channels, i.bits, i.align, i.offset, i.frames), (1, 2, 16, 4, 44, 100));
        let w = wav(1, 16, 1, &[0; 10], Some(0xffff_ffff));
        assert_eq!(wav_info(&w, w.len() as u64).unwrap().size, 10, "a streamed file runs to its end");
        let w = wav(2, 16, 1, &[0; 10], None);
        assert!(wav_info(&w, w.len() as u64).is_none(), "ADPCM gets no bars");
        assert!(wav_info(b"RIFX0000WAVE", 12).is_none());
    }

    #[test]
    fn samples_of_every_width_read_as_buffer_does() {
        let i = |format, bits| WavInfo { format, channels: 1, rate: 1, align: bits / 8, bits, offset: 0, size: 0, frames: 0, seconds: 0.0 };
        assert_eq!(sample(&i(1, 8), &[0], 0), -1.0);
        assert_eq!(sample(&i(1, 16), &0x8000u16.to_le_bytes(), 0), -1.0);
        assert_eq!(sample(&i(1, 24), &[0, 0, 0x80], 0), -1.0);
        assert_eq!(sample(&i(1, 24), &[0xff, 0xff, 0x7f], 0), 8_388_607.0 / 8_388_608.0);
        assert_eq!(sample(&i(1, 32), &i32::MIN.to_le_bytes(), 0), -1.0);
        assert_eq!(sample(&i(3, 32), &0.5f32.to_le_bytes(), 0), 0.5);
        assert_eq!(sample(&i(3, 64), &0.25f64.to_le_bytes(), 0), 0.25);
    }
}
