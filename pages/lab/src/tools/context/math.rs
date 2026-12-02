//! The context-length sums (Bob's public/lab-context-math.js, which the brain also uses for "Apply" and its plans),
//! so the memory meter moves with the slider with no round trip. The KV cache grows with every token: per token it
//! costs the model's own shape (read from its file by the brain, `perToken`) times the element size of the cache type.

pub const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// KV cache quantization: the cache type and its bytes per element.
pub struct Squeeze { pub id: &'static str, pub label: &'static str, pub kind: &'static str, pub bytes: f64, pub hint: &'static str }

pub const SQUEEZE: [Squeeze; 3] = [
    Squeeze { id: "full", label: "F16", kind: "f16", bytes: 2.0, hint: "Unquantized cache. The most memory, the most precise recall." },
    Squeeze { id: "half", label: "Q8_0", kind: "q8_0", bytes: 34.0 / 32.0, hint: "The default. About half the memory, and in practice no worse." },
    Squeeze { id: "quarter", label: "Q4_0", kind: "q4_0", bytes: 18.0 / 32.0, hint: "About a quarter of the memory. Long contexts fit, but recall of small details can slip." },
];

/// The cache type by id; Q8_0 ("half") when unknown.
pub fn squeeze_of(id: &str) -> &'static Squeeze { SQUEEZE.iter().find(|s| s.id == id).unwrap_or(&SQUEEZE[1]) }

/// Compute buffer a model needs on top of its weights and KV cache.
pub const WORK: f64 = 1.5 * GIB;
/// The slider's stops.
pub const STOPS: [u64; 10] = [2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576];
/// The needle-in-a-haystack sizes.
pub const LENGTHS: [u64; 6] = [1024, 4096, 16384, 32768, 65536, 131072];
/// YaRN factors.
pub const STRETCH: [u64; 3] = [1, 2, 4];

/// "1M", "32K", "512".
pub fn k_label(v: u64) -> String {
    if v >= 1_048_576 && v % 1_048_576 == 0 { format!("{}M", v / 1_048_576) } else if v >= 1024 { format!("{}K", js_round(v as f64 / 1024.0) as u64) } else { v.to_string() }
}

/// JavaScript's Math.round (halves go up).
fn js_round(x: f64) -> f64 { (x + 0.5).floor() }
fn gb(b: f64) -> f64 { js_round(b / GIB * 10.0) / 10.0 }

/// Memory the system keeps for itself: 3 GB on a 16 GB machine or less, else 6 GB.
pub fn ram_room(ram: f64) -> f64 { (ram - if ram <= 16.0 * GIB { 3.0 } else { 6.0 } * GIB).max(0.0) }

/// Where a model at one context size lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where { Card, Spill, No }

/// The meter at one size, in GB rounded to one decimal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter { pub ctx: u64, pub kv_gb: f64, pub brain_gb: f64, pub work_gb: f64, pub total_gb: f64, pub card_gb: f64, pub left_gb: f64, pub place: Where }

pub fn meter(file_bytes: f64, per_token: f64, ctx: u64, squeeze: &str, card_bytes: f64, ram_bytes: f64) -> Meter {
    let kv = if per_token > 0.0 { per_token * ctx as f64 * squeeze_of(squeeze).bytes } else { 0.0 };
    let total = file_bytes + kv + WORK;
    let place = if card_bytes > 0.0 && total <= card_bytes { Where::Card } else if total <= card_bytes + ram_room(ram_bytes) { Where::Spill } else { Where::No };
    Meter { ctx, kv_gb: gb(kv), brain_gb: gb(file_bytes), work_gb: gb(WORK), total_gb: gb(total), card_gb: gb(card_bytes), left_gb: gb((card_bytes - total).max(0.0)), place }
}

/// The biggest stop that stays on the GPU, and the biggest that fits at all (0: not even the smallest).
pub fn fit_lines(file_bytes: f64, per_token: f64, max: Option<u64>, squeeze: &str, card_bytes: f64, ram_bytes: f64) -> (u64, u64) {
    let (mut card, mut all) = (0, 0);
    for s in STOPS.iter().copied().filter(|s| max.map(|m| m == 0 || *s <= m).unwrap_or(true)) {
        let m = meter(file_bytes, per_token, s, squeeze, card_bytes, ram_bytes);
        if m.place == Where::Card { card = s; }
        if m.place != Where::No { all = s; }
    }
    (card, all)
}

/// Tokens to words, rounded to the hundred (a token is about three quarters of a word).
pub fn words_for(tokens: u64) -> u64 { (js_round(tokens as f64 * 0.75 / 100.0) * 100.0) as u64 }

/// A whole number with thousands separators ("24,600").
pub fn thousands(v: u64) -> String {
    let d = v.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() { if i > 0 && (d.len() - i) % 3 == 0 { out.push(','); } out.push(c); }
    out
}

/// "How long a context fits before it spills?" as one line, with the sizes behind it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fits { pub card: u64, pub all: u64, pub line: String }

pub fn fits_answer(name: &str, file_bytes: f64, per_token: f64, max: Option<u64>, squeeze: &str, card_bytes: f64, ram_bytes: f64) -> Fits {
    if per_token <= 0.0 { return Fits { card: 0, all: 0, line: format!("The shape of {} could not be read from its file, so this cannot be worked out for it.", name) }; }
    let (card, all) = fit_lines(file_bytes, per_token, max, squeeze, card_bytes, ram_bytes);
    let pages = |t: u64| ((js_round(words_for(t) as f64 / 500.0)) as u64).max(1);
    let line = if all == 0 {
        format!("{} does not fit on this computer even with a short context.", name)
    } else if card_bytes <= 0.0 {
        format!("{} can hold about {} tokens here (about {} words, {} pages) before memory runs out.", name, k_label(all), thousands(words_for(all)), pages(all))
    } else if card == 0 {
        format!("{} is larger than the GPU, so part of it always runs from system RAM. It can still hold about {} tokens (about {} words) before memory runs out.", name, k_label(all), thousands(words_for(all)))
    } else {
        let more = if all > card { format!(" Past that it spills into system RAM and slows down; it can go to about {} before memory runs out.", k_label(all)) } else { String::new() };
        format!("{} keeps a context of about {} tokens (about {} words, {} pages) on the GPU.{}", name, k_label(card), thousands(words_for(card)), pages(card), more)
    };
    Fits { card, all, line }
}

/// One needle-in-a-haystack size: `ok` within the window (times the stretch), `past` beyond the native window.
#[derive(Clone, Debug, PartialEq)]
pub struct Size { pub n: u64, pub label: String, pub ok: bool, pub past: bool }

/// Sizes for the needle test: up to the native window (32K when unknown) times the YaRN factor.
pub fn ladder_sizes(max: Option<u64>, stretch: u64) -> Vec<Size> {
    let native = max.filter(|m| *m > 0);
    let top = native.unwrap_or(32768) * if STRETCH.contains(&stretch) { stretch } else { 1 };
    LENGTHS.iter().map(|&n| Size { n, label: k_label(n), ok: n <= top, past: native.map(|m| n > m).unwrap_or(false) }).collect()
}

/// The slider's stops for a model: up to its window (32K when unknown) times the YaRN factor.
pub fn stops(max: Option<u64>, stretch: u64) -> Vec<u64> {
    let top = max.filter(|m| *m > 0).unwrap_or(32768) * stretch.max(1);
    STOPS.iter().copied().filter(|s| *s <= top).collect()
}

/// Context truncation: given each turn's size (oldest first), the window and room kept for the answer, the first
/// turn that still fits when the newest are kept.
pub fn kept_from(turn_tokens: &[u64], window: u64, reserve: u64) -> usize {
    let mut used = reserve;
    for i in (0..turn_tokens.len()).rev() { used += turn_tokens[i]; if used > window { return i + 1; } }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(k_label(512), "512");
        assert_eq!(k_label(2048), "2K");
        assert_eq!(k_label(32768), "32K");
        assert_eq!(k_label(1048576), "1M");
        assert_eq!(k_label(1536), "2K"); // 1.5 rounds up, as in Bob
        assert_eq!(thousands(24600), "24,600");
        assert_eq!(thousands(100), "100");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(words_for(32768), 24600);
    }

    #[test]
    fn meter_places_the_model() {
        // 4 GB weights, 100 KB per token, 16 GB GPU, 32 GB RAM.
        let (f, pt, card, ram) = (4.0 * GIB, 100.0 * 1024.0, 16.0 * GIB, 32.0 * GIB);
        let m = meter(f, pt, 8192, "half", card, ram);
        assert_eq!(m.place, Where::Card);
        assert_eq!(m.brain_gb, 4.0);
        assert_eq!(m.work_gb, 1.5);
        assert_eq!(m.kv_gb, gb(100.0 * 1024.0 * 8192.0 * 34.0 / 32.0));
        assert_eq!(m.card_gb, 16.0);
        assert!(m.left_gb > 0.0);
        assert_eq!(meter(f, pt, 131072, "full", card, ram).place, Where::Spill);
        assert_eq!(meter(f, pt, 1048576, "full", card, ram).place, Where::No);
        // No GPU known: never "card".
        assert_eq!(meter(f, pt, 2048, "half", 0.0, ram).place, Where::Spill);
        // Unknown shape: no KV cache.
        assert_eq!(meter(f, 0.0, 2048, "half", card, ram).kv_gb, 0.0);
    }

    #[test]
    fn squeeze_falls_back_to_q8() {
        assert_eq!(squeeze_of("quarter").kind, "q4_0");
        assert_eq!(squeeze_of("nope").id, "half");
        assert_eq!(squeeze_of("full").bytes, 2.0);
    }

    #[test]
    fn ram_room_keeps_some_for_the_system() {
        assert_eq!(ram_room(16.0 * GIB), 13.0 * GIB);
        assert_eq!(ram_room(32.0 * GIB), 26.0 * GIB);
        assert_eq!(ram_room(2.0 * GIB), 0.0);
    }

    #[test]
    fn fits_lines_and_answers() {
        let (f, pt, card, ram) = (4.0 * GIB, 100.0 * 1024.0, 16.0 * GIB, 32.0 * GIB);
        let (c, a) = fit_lines(f, pt, None, "half", card, ram);
        assert!(c > 0 && a >= c);
        // Each stop is checked by the meter.
        assert_eq!(meter(f, pt, c, "half", card, ram).place, Where::Card);
        let next = STOPS.iter().copied().find(|s| *s > c).unwrap();
        assert_ne!(meter(f, pt, next, "half", card, ram).place, Where::Card);
        // A window limit caps both.
        assert_eq!(fit_lines(f, pt, Some(8192), "half", card, ram), (8192, 8192));
        let x = fits_answer("Qwen", f, pt, None, "half", card, ram);
        assert_eq!((x.card, x.all), (c, a));
        assert!(x.line.starts_with(&format!("Qwen keeps a context of about {} tokens", k_label(c))), "{}", x.line);
        assert!(fits_answer("Qwen", f, 0.0, None, "half", card, ram).line.contains("could not be read"));
        assert!(fits_answer("Big", 200.0 * GIB, pt, None, "half", card, ram).line.contains("does not fit"));
        assert!(fits_answer("Big", 20.0 * GIB, pt, None, "half", card, ram).line.contains("larger than the GPU"));
        assert!(fits_answer("NoGpu", f, pt, None, "half", 0.0, ram).line.contains("can hold about"));
    }

    #[test]
    fn needle_sizes_follow_the_window_and_stretch() {
        let s = ladder_sizes(Some(32768), 1);
        assert_eq!(s.iter().filter(|x| x.ok).count(), 4);
        assert!(s.iter().all(|x| !x.past || x.n > 32768));
        let s = ladder_sizes(Some(32768), 4);
        assert!(s.iter().all(|x| x.ok));
        assert!(s.iter().find(|x| x.n == 65536).unwrap().past);
        // Unknown window: 32K, and nothing is "past".
        let s = ladder_sizes(None, 4);
        assert!(s.iter().all(|x| x.ok && !x.past));
        // A YaRN factor that is not offered counts as none.
        assert_eq!(ladder_sizes(Some(4096), 3).iter().filter(|x| x.ok).count(), 2);
        assert_eq!(stops(Some(8192), 1), vec![2048, 4096, 8192]);
        assert_eq!(stops(None, 1).last(), Some(&32768));
    }

    #[test]
    fn kept_from_keeps_the_newest_turns() {
        assert_eq!(kept_from(&[100, 100, 100], 2048, 300), 0);
        assert_eq!(kept_from(&[500, 500, 500, 500], 1500, 300), 2);
        assert_eq!(kept_from(&[3000], 2048, 300), 1);
    }
}
