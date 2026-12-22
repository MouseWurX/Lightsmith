//! Whose voice is it (Bob's meeting-notes.js): each piece of talk becomes a short list of numbers (the average shape
//! of its sound and its middle pitch), and pieces whose numbers are close get the same speaker number. A guess, not
//! voice identification: nothing is kept, and it works best with 2 to 4 people who don't talk over each other.

use std::f64::consts::PI;

pub const RATE: usize = 16000;
const N: usize = 512;
const BANDS: usize = 20;
/// Two groups whose middles are closer than this are one voice.
const ONE_VOICE: f64 = 3.0;
/// Long meetings: this many pieces are grouped, the rest go to the nearest speaker.
const GROUPED: usize = 400;

type Voice = Vec<f64>;

/// In place, the length a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        for i in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f64).sin_cos();
                let (a, b) = (i + k, i + k + len / 2);
                let (ar, ai) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - ar, im[a] - ai);
                re[a] += ar;
                im[a] += ai;
            }
        }
        len <<= 1;
    }
}

/// The band's first bin: spaced like hearing is (log), 100 Hz to 4 kHz.
fn edge(i: usize) -> usize {
    (100.0 * 40f64.powf(i as f64 / BANDS as f64) * N as f64 / RATE as f64).round() as usize
}

/// Autocorrelation, 80 to 400 Hz; the shortest lag near the best, so 220 Hz isn't heard as 110. 0 for no pitch.
fn pitch_of(x: &[f32]) -> f64 {
    let (lo, hi) = (RATE / 400, RATE / 80);
    let r: Vec<f64> = (0..=hi).map(|l| if l < lo { 0.0 } else { (0..400).map(|i| f64::from(x[i]) * f64::from(x[i + l])).sum() }).collect();
    let best = r.iter().copied().fold(0.0, f64::max);
    if best <= 0.0 {
        return 0.0;
    }
    (lo + 1..hi).find(|&l| r[l] >= 0.85 * best && r[l] >= r[l - 1] && r[l] >= r[l + 1]).map_or(0.0, |l| RATE as f64 / l as f64)
}

/// One piece's voice, or None when it is too short or too quiet to tell.
pub fn voice_of(x: &[f32], start: f64, end: f64) -> Option<Voice> {
    let a = (start.max(0.0) * RATE as f64) as usize;
    let b = x.len().checked_sub(N + 800)?.min((end.max(0.0) * RATE as f64) as usize);
    if b < a + N * 4 {
        return None;
    }
    let hop = ((b - a) / 200).max(160);
    let mut shape = vec![0.0; BANDS];
    let (mut frames, mut pitches) = (0usize, Vec::new());
    for at in (a..b).step_by(hop) {
        let piece = &x[at..];
        if piece[..N].iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() < 1e-4 {
            continue; // quiet
        }
        let mut re: Vec<f64> = piece[..N].iter().enumerate().map(|(i, v)| f64::from(*v) * (0.5 - 0.5 * (2.0 * PI * i as f64 / (N - 1) as f64).cos())).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        let bands: Vec<f64> = (0..BANDS).map(|k| (1e-9 + (edge(k)..edge(k + 1).max(edge(k) + 1)).map(|j| re[j] * re[j] + im[j] * im[j]).sum::<f64>()).ln()).collect();
        let mean = bands.iter().sum::<f64>() / BANDS as f64;
        for (s, v) in shape.iter_mut().zip(&bands) {
            *s += v - mean; // shape, not loudness
        }
        frames += 1;
        let p = pitch_of(piece);
        if p > 0.0 {
            pitches.push(p);
        }
    }
    if frames < 3 {
        return None;
    }
    pitches.sort_by(f64::total_cmp);
    let pitch = pitches.get(pitches.len() / 2).copied().unwrap_or(150.0);
    let mut out: Voice = shape.iter().map(|s| s / frames as f64).collect();
    out.push(pitch.ln() * 6.0);
    Some(out)
}

fn dist(p: &[f64], q: &[f64]) -> f64 {
    p.iter().zip(q).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()
}

/// Every way of grouping by joining the two closest groups (average distance), from `k_max` groups down to 1: the
/// group number of each item, by how many groups there are.
fn groupings(vs: &[Voice], k_max: usize) -> Vec<Vec<usize>> {
    let n = vs.len();
    // sums[i][j]: the total distance between groups i and j, kept up to date as groups join.
    let mut sums: Vec<Vec<f64>> = vs.iter().map(|p| vs.iter().map(|q| dist(p, q)).collect()).collect();
    let mut groups: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut out = vec![Vec::new(); k_max + 1];
    loop {
        if groups.len() <= k_max {
            let mut l = vec![0; n];
            for (g, items) in groups.iter().enumerate() {
                for i in items {
                    l[*i] = g;
                }
            }
            out[groups.len()] = l;
        }
        if groups.len() <= 1 {
            return out;
        }
        let (mut best, mut bi, mut bj) = (f64::INFINITY, 0, 1);
        for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                let l = sums[i][j] / (groups[i].len() * groups[j].len()) as f64;
                if l < best {
                    (best, bi, bj) = (l, i, j);
                }
            }
        }
        let gone = groups.remove(bj);
        groups[bi].extend(gone);
        let row = sums.remove(bj);
        for r in &mut sums {
            let v = r.remove(bj);
            r[bi] += v;
        }
        for (j, v) in row.iter().enumerate().filter(|(j, _)| *j != bj) {
            let j = if j > bj { j - 1 } else { j };
            if j != bi {
                sums[bi][j] += v;
            }
        }
    }
}

/// The middle of each group.
fn middles(vs: &[Voice], labels: &[usize]) -> Vec<Voice> {
    let k = labels.iter().max().map_or(0, |m| m + 1);
    (0..k)
        .map(|g| {
            let m: Vec<&Voice> = vs.iter().zip(labels).filter(|(_, l)| **l == g).map(|(v, _)| v).collect();
            (0..vs[0].len()).map(|i| m.iter().map(|v| v[i]).sum::<f64>() / m.len() as f64).collect()
        })
        .collect()
}

/// How far apart the two closest groups' middles are.
fn apart(vs: &[Voice], labels: &[usize]) -> f64 {
    let m = middles(vs, labels);
    let mut near = f64::INFINITY;
    for i in 0..m.len() {
        for j in i + 1..m.len() {
            near = near.min(dist(&m[i], &m[j]));
        }
    }
    near
}

/// How much tighter the groups are inside than between: -1 to 1.
fn silhouette(vs: &[Voice], labels: &[usize]) -> f64 {
    let k = labels.iter().max().map_or(0, |m| m + 1);
    let mut s = 0.0;
    for (i, v) in vs.iter().enumerate() {
        let mut by = vec![(0.0, 0usize); k];
        for (j, w) in vs.iter().enumerate().filter(|(j, _)| *j != i) {
            by[labels[j]].0 += dist(v, w);
            by[labels[j]].1 += 1;
        }
        let mean = |g: usize| if by[g].1 > 0 { by[g].0 / by[g].1 as f64 } else { 0.0 };
        let a = mean(labels[i]);
        let b = (0..k).filter(|g| *g != labels[i]).map(mean).fold(f64::INFINITY, f64::min);
        if b.is_finite() && a.max(b) > 0.0 {
            s += (b - a) / a.max(b);
        }
    }
    s / vs.len() as f64
}

/// A speaker number for each piece, from 1, in the order people first speak. `people` is how many the user said
/// there are, or 0. A piece too short to tell takes the speaker before it.
pub fn guess_speakers(voices: &[Option<Voice>], people: usize) -> Vec<usize> {
    let vs: Vec<Voice> = voices.iter().flatten().cloned().collect();
    let z = &vs[..vs.len().min(GROUPED)];
    let mut labels = vec![0; z.len()];
    if z.len() >= 2 && people != 1 {
        let ways = groupings(z, z.len().min(8));
        if people >= 2 {
            labels = ways[people.min(z.len()).min(8)].clone();
        } else {
            // More speakers must make the groups clearly tighter to win.
            let mut best = 0.25;
            for k in 2..=(z.len() / 2).min(6) {
                if apart(z, &ways[k]) < ONE_VOICE {
                    if k == 2 {
                        break;
                    }
                    continue;
                }
                let s = silhouette(z, &ways[k]);
                if s > best + if k > 2 { 0.04 } else { 0.0 } {
                    best = s;
                    labels = ways[k].clone();
                }
            }
        }
    }
    if vs.len() > z.len() {
        let mid = middles(z, &labels);
        for v in &vs[z.len()..] {
            labels.push((0..mid.len()).min_by(|a, b| dist(v, &mid[*a]).total_cmp(&dist(v, &mid[*b]))).unwrap_or(0));
        }
    }
    let mut order: Vec<usize> = Vec::new();
    let mut told = labels.iter().map(|l| {
        order.iter().position(|o| o == l).unwrap_or_else(|| {
            order.push(*l);
            order.len() - 1
        }) + 1
    });
    let mut out: Vec<usize> = voices.iter().map(|v| if v.is_some() { told.next().unwrap_or(1) } else { 0 }).collect();
    let first = out.iter().copied().find(|n| *n > 0).unwrap_or(1);
    for i in 0..out.len() {
        if out[i] == 0 {
            out[i] = if i > 0 { out[i - 1] } else { first };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Talk made of a pitch, its overtones shaped by a mouth-like peak, and a little wobble.
    fn talk(pitch: f64, peak: f64, secs: f64, seed: f64) -> Vec<f32> {
        (0..(secs * RATE as f64) as usize)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let p = pitch * (1.0 + 0.02 * (2.0 * PI * 3.0 * t + seed).sin());
                let v: f64 = (1..12).map(|h| (-((p * h as f64 - peak) / 500.0).powi(2)).exp() * (2.0 * PI * p * h as f64 * t).sin()).sum();
                (v * 0.1) as f32
            })
            .collect()
    }

    #[test]
    fn two_voices_are_told_apart_and_one_stays_one() {
        let parts = [(110.0, 600.0), (220.0, 1800.0), (110.0, 600.0), (220.0, 1800.0), (110.0, 600.0), (110.0, 600.0)];
        let mut x = Vec::new();
        for (i, (p, k)) in parts.iter().enumerate() {
            x.extend(talk(*p, *k, 2.0, i as f64));
        }
        x.extend(vec![0.0; RATE]);
        let v: Vec<Option<Voice>> = (0..6).map(|i| voice_of(&x, i as f64 * 2.0, i as f64 * 2.0 + 2.0)).collect();
        assert_eq!(guess_speakers(&v, 0), [1, 2, 1, 2, 1, 1]);
        assert_eq!(guess_speakers(&v, 2), [1, 2, 1, 2, 1, 1]);
        assert_eq!(guess_speakers(&v, 1), [1; 6]);
        let one: Vec<_> = [0, 2, 4, 5].iter().map(|i| v[*i].clone()).collect();
        assert_eq!(guess_speakers(&one, 0), [1; 4]);
        // Too short to tell: the speaker before it, or the first one told.
        assert_eq!(guess_speakers(&[None, v[0].clone(), v[1].clone(), None], 2), [1, 1, 2, 2]);
        assert_eq!(guess_speakers(&[None, None], 0), [1, 1]);
        assert!(voice_of(&x, 0.0, 0.05).is_none() && voice_of(&x, 12.0, 13.0).is_none());
    }
}
