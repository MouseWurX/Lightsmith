// The brain cube's sums, with no drawing: ported from the page (public/lab-watch-math.js layoutOf, loadOrder, slosh,
// mapLook; public/mind-cube.js ready, gone, fill and the events), so quick view's cube builds, fills, drains and lights
// up the same way his page's does. Everything here takes the time as a number (seconds), so the tests can drive it.
//
// Live experts are strictly real time (the owner, Dec 2 2026): an expert is lit at full strength on the first frame
// after the engine uses it, goes dark on the next frame that shows a newer word without it (or the reply ending), and
// stays steadily lit while it is picked word after word. Every frame shows every expert picked since the frame before,
// so none is missed. No fade, no trail, no ease: `Lights` holds only "lit" and "dark".
use serde_json::Value;
use std::collections::HashMap;

// ---- the numbers, as on the page ----
pub const CUBE_SPEED: f64 = 28.0; // words a second when a finished reply is played back (older engines)
pub const LIVE_FPS: f64 = 30.0; // at most this many frames a second while words stream (each shows every pick since the last)
pub const IDLE_FPS: f64 = 28.0; // at most this many while only the lantern or a load-in moves
pub const FILL_START: f32 = 0.04;
pub const FILL_LAST: f32 = 0.1;
pub const FILL_STEP_MS: f64 = 350.0;
pub const FILL_DONE_MS: f64 = 500.0;
pub const FILL_WAIT_MS: f64 = 1500.0;
pub const FILL_GUESS_MS: f64 = 12000.0;
pub const CUBE_IN_MS: f64 = 1600.0;
pub const CUBE_OUT_MS: f64 = 1100.0;
pub const VASE_IN_MS: f64 = 3200.0;
pub const DRAIN_OUT_MS: f64 = 2200.0;
pub const WAVE: f32 = 0.035; // Vase and Drain: the newest blocks shine like the surface of water
pub const MAX_EXPERTS: usize = 4096;
pub const MAX_LAYERS: usize = 512;

// One colour for each skill (Okabe and Ito's set and more, as SKILL_LOOKS on the page).
pub const SKILL_LOOKS: [(u8, u8, u8); 16] = [
    (0xE6, 0x9F, 0x00), (0x56, 0xB4, 0xE9), (0x00, 0x9E, 0x73), (0xF0, 0xE4, 0x42), (0xCC, 0x79, 0xA7), (0xD5, 0x5E, 0x00),
    (0x00, 0x72, 0xB2), (0x9B, 0x8C, 0xFF), (0x7B, 0xD8, 0x8F), (0xFF, 0x8A, 0x80), (0xB0, 0xBE, 0xC5), (0xA1, 0x88, 0x7F),
    (0x00, 0xC2, 0xC7), (0xC5, 0xE0, 0x63), (0xE0, 0x6F, 0xE0), (0xFF, 0xC9, 0xA8),
];

// While a brain loads, the block fills like a progress bar as its weights come in.
pub fn fill_to(pct: f64) -> f32 {
    FILL_START + (1.0 - FILL_START - FILL_LAST) * (pct.clamp(0.0, 100.0) as f32) / 100.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadStyle { Dissolve, Vase }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnloadStyle { Drain, Erode }
impl LoadStyle {
    pub const ALL: [LoadStyle; 2] = [LoadStyle::Dissolve, LoadStyle::Vase];
    pub fn label(self) -> &'static str { match self { LoadStyle::Dissolve => "Dissolve", LoadStyle::Vase => "Vase, then fill" } }
    pub fn ms(self) -> f64 { match self { LoadStyle::Vase => VASE_IN_MS, LoadStyle::Dissolve => CUBE_IN_MS } }
    fn order(self) -> Order { match self { LoadStyle::Vase => Order::Vase, LoadStyle::Dissolve => Order::Random } }
}
impl UnloadStyle {
    pub const ALL: [UnloadStyle; 2] = [UnloadStyle::Drain, UnloadStyle::Erode];
    pub fn label(self) -> &'static str { match self { UnloadStyle::Drain => "Drain", UnloadStyle::Erode => "Erode" } }
    pub fn ms(self) -> f64 { match self { UnloadStyle::Drain => DRAIN_OUT_MS, UnloadStyle::Erode => CUBE_OUT_MS } }
    fn order(self) -> Order { match self { UnloadStyle::Drain => Order::Vase, UnloadStyle::Erode => Order::Erode } }
}

// ---- where everything sits (layoutOf, with no weight sizes: the cube in Bob's thinking has none) ----
// Every layer is a floor of W by D cells; the experts fill each floor row by row. When the experts don't fill the
// last rows (128 experts on a 12 by 12 floor leave 16 holes), the holes become a grey block dead centre, so the cube
// is whole.
#[derive(Clone, Debug)]
pub struct Layout {
    pub experts: usize,
    pub layers: usize,
    pub w: usize,
    pub d: usize,
    pub fill: bool,
    pub expert_cell: Vec<u32>,
    pub cell_expert: Vec<i32>,
    pub core: Vec<bool>,
}

pub fn side_of(n: usize) -> usize { (n as f64).sqrt().ceil() as usize }

impl Layout {
    pub fn of(experts: usize, layers: usize) -> Layout {
        let e = experts.clamp(1, MAX_EXPERTS);
        let l = layers.clamp(1, MAX_LAYERS);
        let s = side_of(e);
        let w = s + s % 2; // so a centre block sits dead centre
        let dd = e.div_ceil(w);
        let d = dd + dd % 2;
        let holes = w * d - e;
        let (mut fw, mut fd, mut fill) = (0usize, 0usize, false);
        if holes > 0 {
            let mut best: Option<(usize, usize)> = None;
            let mut a = 2;
            while a <= w {
                if holes % a == 0 {
                    let b = holes / a;
                    if b <= d && (w - a) % 2 == 0 && (d - b) % 2 == 0 {
                        let better = match best { None => true, Some((x, y)) => a.abs_diff(b) < x.abs_diff(y) };
                        if better { best = Some((a, b)); }
                    }
                }
                a += 2;
            }
            if let Some((a, b)) = best { fw = a; fd = b; fill = true; }
        }
        let (x0, z0) = ((w - fw) / 2, (d - fd) / 2);
        let mut core = vec![false; w * d];
        for z in 0..fd { for x in 0..fw { core[(z0 + z) * w + x0 + x] = true; } }
        let mut expert_cell = Vec::with_capacity(e);
        for (i, c) in core.iter().enumerate() { if expert_cell.len() < e && !c { expert_cell.push(i as u32); } }
        let mut cell_expert = vec![-1i32; w * d];
        for (ex, &c) in expert_cell.iter().enumerate() { cell_expert[c as usize] = ex as i32; }
        Layout { experts: e, layers: l, w, d, fill, expert_cell, cell_expert, core }
    }
    pub fn cells(&self) -> usize { self.w * self.d }
    pub fn floors(&self) -> usize { self.layers }
    // a cell that has a block: an expert, or the grey centre block
    pub fn solid(&self, i: usize) -> bool { self.cell_expert[i] >= 0 || (self.fill && self.core[i]) }
    pub fn cell_of(&self, expert: usize) -> Option<(usize, usize)> {
        self.expert_cell.get(expert).map(|&c| (c as usize % self.w, c as usize / self.w))
    }
}

// ---- load in, load out (loadOrder): every place gets a rank 0..1; it shows once the load has passed it ----
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order { Random, Vase, Erode }

// The page's small seeded random (mulberry32), so the same seed makes the same Dissolve.
pub struct Seeded(u32);
impl Seeded {
    pub fn new(seed: u32) -> Self { Seeded(if seed == 0 { 1 } else { seed }) }
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B79F5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64) / 4294967296.0
    }
}

// Vase, then fill: the water's surface tips one way then the other as it climbs, settling near the top.
pub fn slosh(f: usize, x: usize, z: usize, w: usize, d: usize, floors: usize) -> f64 {
    let nx = if w > 1 { x as f64 / (w - 1) as f64 - 0.5 } else { 0.0 };
    let nz = if d > 1 { z as f64 / (d - 1) as f64 - 0.5 } else { 0.0 };
    let k = if floors > 1 { f as f64 / (floors - 1) as f64 } else { 0.0 };
    let f_ = f as f64;
    let tip = (floors as f64 * 0.12).clamp(1.0, 3.0) * (1.0 - 0.7 * k);
    let turn = f_ * 0.45;
    f_ + tip * (turn.cos() * nx + turn.sin() * 0.7 * nz) + 0.35 * (nx * 9.0 + f_ * 0.9).sin() * (nz * 7.0 - f_ * 0.6).cos() * (1.0 - 0.5 * k)
}

pub fn load_order(order: Order, w: usize, d: usize, floors: usize, seed: u32) -> Vec<f32> {
    let per = w * d;
    let n = per * floors;
    let mut rank = vec![0f32; n];
    if n == 0 { return rank; }
    let ring = |i: usize| (i % w).min(w - 1 - i % w).min(i / w).min(d - 1 - i / w);
    let (cx, cz) = ((w as f64 - 1.0) / 2.0, (d as f64 - 1.0) / 2.0);
    let around = |i: usize| ((i / w) as f64 - cz).atan2((i % w) as f64 - cx);
    let mut seq: Vec<usize> = Vec::with_capacity(n);
    match order {
        Order::Random => {
            seq.extend(0..n);
            let mut r = Seeded::new(seed);
            for i in (1..n).rev() { let j = (r.next() * (i + 1) as f64).floor() as usize; seq.swap(i, j.min(i)); }
        }
        Order::Erode => { // deepest first, the surface last, roughened so it wears away unevenly
            let mut r = Seeded::new(seed);
            let mut deep: Vec<(f64, usize)> = Vec::with_capacity(n);
            for f in 0..floors { for i in 0..per { deep.push((ring(i).min(f).min(floors - 1 - f) as f64 + r.next() * 2.5, f * per + i)); } }
            deep.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            seq.extend(deep.into_iter().map(|x| x.1));
        }
        Order::Vase => { // the outer wall round and round to the top, then the inside poured in like water
            let mut wall: Vec<usize> = (0..per).filter(|&i| ring(i) == 0).collect();
            wall.sort_by(|&a, &b| around(a).partial_cmp(&around(b)).unwrap_or(std::cmp::Ordering::Equal));
            for f in 0..floors { for &i in &wall { seq.push(f * per + i); } }
            let mut pour: Vec<(f64, usize)> = Vec::new();
            for f in 0..floors { for i in (0..per).filter(|&i| ring(i) > 0) { pour.push((slosh(f, i % w, i / w, w, d, floors), f * per + i)); } }
            pour.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            seq.extend(pour.into_iter().map(|x| x.1));
        }
    }
    for (k, slot) in seq.into_iter().enumerate() { rank[slot] = k as f32 / n as f32; }
    rank
}

// How the cube is turned (the owner's ask, Dec 2 2026: click and drag the cube to turn it freely, in all three axes,
// and it stays where it is left; double-click puts it back). A rotation, as its three rows: the screen's right, its
// up and the direction toward the viewer, each in the cube's own axes (x across, z across, then floors up). Drawn
// only when it changes, so a turned cube costs nothing more at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View { pub m: [[f32; 3]; 3] }
const R2: f32 = std::f32::consts::FRAC_1_SQRT_2;
const R6: f32 = 0.408_248_3; // 1 / sqrt 6
const R3: f32 = 0.577_350_3; // 1 / sqrt 3
// the usual view: from above the +x, +z corner, every axis the same length on screen
impl Default for View { fn default() -> Self { View { m: [[R2, -R2, 0.0], [-R6, -R6, 2.0 * R6], [R3, R3, R3]] } } }
impl View {
    // Which x side, z side and floor side (top +1, bottom -1) face the viewer.
    pub fn sides(&self) -> (i32, i32, i32) {
        let t = self.m[2];
        let s = |v: f32| if v >= 0.0 { 1 } else { -1 };
        (s(t[0]), s(t[1]), s(t[2]))
    }
    // Turned by a drag of (dx, dy) points: left and right turns it round its own upright (like a turntable), up and
    // down tips it toward or away round the screen's level. Together they reach every way round.
    pub fn dragged(self, dx: f32, dy: f32) -> View {
        let k = std::f32::consts::TAU / 400.0; // a full turn for every 400 points
        let [mut r, mut u, mut t] = self.m;
        let turn = |a: [f32; 3], b: [f32; 3], th: f32| -> ([f32; 3], [f32; 3]) {
            let (sn, c) = th.sin_cos();
            ([c * a[0] + sn * b[0], c * a[1] + sn * b[1], c * a[2] + sn * b[2]], [c * b[0] - sn * a[0], c * b[1] - sn * a[1], c * b[2] - sn * a[2]])
        };
        let (sn, c) = (-dx * k).sin_cos(); // the near side moves right with the pointer
        let spin = |a: [f32; 3]| [c * a[0] + sn * a[1], c * a[1] - sn * a[0], a[2]];
        (r, u, t) = (spin(r), spin(u), spin(t));
        (u, t) = turn(u, t, -dy * k); // and down with it
        View { m: orthonormal([r, u, t]) }
    }
    pub fn to_array(&self) -> [f32; 9] { let m = self.m; [m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]] }
    // A saved view, or the usual one if it isn't a proper rotation.
    pub fn from_array(a: &[f32]) -> View {
        if a.len() != 9 || a.iter().any(|v| !v.is_finite()) { return View::default(); }
        let m = orthonormal([[a[0], a[1], a[2]], [a[3], a[4], a[5]], [a[6], a[7], a[8]]]);
        if m.iter().flatten().any(|v| !v.is_finite()) { View::default() } else { View { m } }
    }
}
// Small rounding errors add up over many drags: straighten the rows again (right, then up, then toward = up x right).
fn orthonormal([r, u, _]: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let norm = |a: [f32; 3]| { let l = dot(a, a).sqrt(); [a[0] / l, a[1] / l, a[2] / l] };
    let r = norm(r);
    let d = dot(u, r);
    let u = norm([u[0] - d * r[0], u[1] - d * r[1], u[2] - d * r[2]]);
    let t = [u[1] * r[2] - u[2] * r[1], u[2] * r[0] - u[0] * r[2], u[0] * r[1] - u[1] * r[0]];
    [r, u, t]
}

// One block to draw: floor f, cell i, and how strongly it shines as the water's surface (0 = not at all).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vis { pub f: u16, pub i: u32, pub wave: f32, pub faces: u8 } // faces: 1 top, 2 the +z side, 4 the +x side (only those not hidden by a block next to it)

// The blocks that can be seen from the lantern's one viewpoint (above, from the +x, +z side): a block shows when it
// is in, and the block above it or in front of it on either side is not. At rest that is only the three near faces
// of the cube; while it fills, the water's surface too. Far to near, so later ones paint over earlier ones.
pub fn visible(lay: &Layout, order: Option<&[f32]>, reveal: f32, wave_on: bool) -> Vec<Vis> { visible_from(lay, order, reveal, wave_on, (1, 1, 1)) }

// The same from a turned view: `sides` says which x side, z side and floor side face the viewer (+1 or -1,
// View::sides); faces bits 1, 2 and 4 then mean those sides. Far to near along each axis, so the painter's order holds.
pub fn visible_from(lay: &Layout, order: Option<&[f32]>, reveal: f32, wave_on: bool, sides: (i32, i32, i32)) -> Vec<Vis> {
    let (w, d, fl) = (lay.w, lay.d, lay.floors());
    let (sx, sz, sf) = sides;
    let per = w * d;
    let shown = |f: usize, i: usize| -> bool {
        if !lay.solid(i) { return false; }
        if reveal >= 1.0 { return true; }
        match order { Some(o) => o.get(f * per + i).is_some_and(|&r| r < reveal), None => false }
    };
    let mut out = Vec::new();
    for f in 0..fl {
        for i in 0..per {
            if !shown(f, i) { continue; }
            let (x, z) = (i % w, i / w);
            let z_edge = if sz > 0 { z + 1 >= d } else { z == 0 };
            let x_edge = if sx > 0 { x + 1 >= w } else { x == 0 };
            let z_next = if sz > 0 { i + w } else { i.wrapping_sub(w) };
            let x_next = if sx > 0 { i + 1 } else { i.wrapping_sub(1) };
            let f_out = if sf > 0 { f + 1 >= fl || !shown(f + 1, i) } else { f == 0 || !shown(f - 1, i) };
            let faces = (if f_out { 1 } else { 0 }) | (if z_edge || !shown(f, z_next) { 2 } else { 0 }) | (if x_edge || !shown(f, x_next) { 4 } else { 0 });
            let mut wave = 0.0;
            if wave_on && reveal < 1.0 {
                if let Some(o) = order { let dd = reveal - o[f * per + i]; if (0.0..=WAVE).contains(&dd) { wave = 1.0 - dd / WAVE; } }
            }
            if faces != 0 || wave > 0.0 { out.push(Vis { f: f as u16, i: i as u32, wave, faces: if wave > 0.0 { faces | 1 } else { faces } }); }
        }
    }
    // a block can hide another only if it is no farther along any axis, so any order rising along all three is safe
    let key = |v: &Vis| sx as i64 * (v.i as usize % w) as i64 + sz as i64 * (v.i as usize / w) as i64 + sf as i64 * v.f as i64;
    out.sort_by_key(key);
    out
}

// ---- the experts lit right now ----
// pending: every expert picked since the last frame (a bit per layer and expert); shown: what this frame shows.
#[derive(Clone, Debug)]
pub struct Lights {
    layers: usize,
    experts: usize,
    stride: usize,
    pending: Vec<u64>,
    has_pending: bool,
    end_pending: bool,
    shown: Vec<u64>,
    list: Vec<(u16, u16)>,
}

impl Lights {
    pub fn new(layers: usize, experts: usize) -> Self {
        let stride = experts.div_ceil(64).max(1);
        Lights { layers, experts, stride, pending: vec![0; layers * stride], has_pending: false, end_pending: false, shown: vec![0; layers * stride], list: Vec::new() }
    }
    pub fn fits(&self, layers: usize, experts: usize) -> bool { self.layers == layers && self.experts == experts }
    // One word: the experts picked on each layer. Ids out of range are skipped.
    pub fn feed_word<I: AsRef<[u32]>>(&mut self, row: &[I]) {
        for (l, ids) in row.iter().enumerate().take(self.layers) {
            for &e in ids.as_ref() {
                let e = e as usize;
                if e < self.experts { self.pending[l * self.stride + e / 64] |= 1u64 << (e % 64); self.has_pending = true; }
            }
        }
        self.end_pending = false; // a new word after an end belongs to the next reply
    }
    // The reply ended: the next frame with nothing new shows every expert dark.
    pub fn end(&mut self) { self.end_pending = true; }
    pub fn clear(&mut self) { self.pending.fill(0); self.shown.fill(0); self.list.clear(); self.has_pending = false; self.end_pending = false; }
    // Something for the next frame to show.
    pub fn news(&self) -> bool { self.has_pending || (self.end_pending && !self.list.is_empty()) }
    // One frame. Returns true when what is lit changed.
    pub fn frame(&mut self) -> bool {
        if self.has_pending {
            let changed = self.pending != self.shown;
            std::mem::swap(&mut self.pending, &mut self.shown);
            self.pending.fill(0);
            self.has_pending = false;
            if changed { self.relist(); }
            return changed;
        }
        if self.end_pending {
            self.end_pending = false;
            let changed = !self.list.is_empty();
            self.shown.fill(0);
            self.list.clear();
            return changed;
        }
        false
    }
    fn relist(&mut self) {
        self.list.clear();
        for l in 0..self.layers {
            for k in 0..self.stride {
                let mut b = self.shown[l * self.stride + k];
                while b != 0 { let t = b.trailing_zeros() as usize; self.list.push((l as u16, (k * 64 + t) as u16)); b &= b - 1; }
            }
        }
    }
    // Full strength or nothing: there is no in-between.
    pub fn strength(&self, layer: usize, expert: usize) -> f32 {
        if layer < self.layers && expert < self.experts && self.shown[layer * self.stride + expert / 64] & (1u64 << (expert % 64)) != 0 { 1.0 } else { 0.0 }
    }
    pub fn lit(&self) -> &[(u16, u16)] { &self.list }
}

// One word's picks from the stream: [[ids] per layer].
pub fn row_of(v: &Value) -> Vec<Vec<u32>> {
    v.as_array().map(|ls| ls.iter().map(|ids| ids.as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).filter(|&x| x < MAX_EXPERTS as u64).map(|x| x as u32).collect()).unwrap_or_default()).collect()).unwrap_or_default()
}

// A finished reply played back word by word (an engine that only sends the trace at the end).
#[derive(Clone, Debug)]
pub struct Replay { pub rows: Vec<Vec<Vec<u32>>>, pub next: usize, pub t0: f64 }
impl Replay {
    pub fn due(&self, now: f64) -> usize { if now < self.t0 { 0 } else { (((now - self.t0) * CUBE_SPEED).floor() as usize + 1).min(self.rows.len()) } }
}

// A load in or out: reveal runs from `from` to `to` over `ms`.
#[derive(Clone, Copy, Debug)]
pub struct Sweep { pub from: f32, pub to: f32, pub t0: f64, pub ms: f64 }
impl Sweep {
    pub fn at(&self, now: f64) -> f32 {
        let k = if self.ms <= 0.0 { 1.0 } else { ((now - self.t0) * 1000.0 / self.ms).clamp(0.0, 1.0) as f32 };
        self.from + (self.to - self.from) * k
    }
    pub fn done(&self, now: f64) -> bool { self.ms <= 0.0 || (now - self.t0) * 1000.0 >= self.ms }
}

// ---- the brain's shape and colours ----
#[derive(Clone, Debug, PartialEq)]
pub struct Shape { pub label: String, pub experts: usize, pub layers: usize, pub kind: String, pub used: usize }
impl Shape {
    pub fn from_json(s: &Value) -> Option<Shape> {
        let experts = s.get("experts")?.as_f64()?.floor() as usize;
        let layers = s.get("layers")?.as_f64()?.floor() as usize;
        if experts == 0 || layers == 0 { return None; }
        Some(Shape {
            label: s.get("label").and_then(|x| x.as_str()).unwrap_or("Bob").to_string(),
            experts: experts.min(MAX_EXPERTS), layers: layers.min(MAX_LAYERS),
            kind: if s.get("kind").and_then(|x| x.as_str()) == Some("neurons") { "neurons".into() } else { "experts".into() },
            used: s.get("used").and_then(|x| x.as_f64()).unwrap_or(0.0).max(0.0) as usize,
        })
    }
    fn same(&self, o: &Shape) -> bool { self.label == o.label && self.experts == o.experts && self.layers == o.layers }
}

// The colours of this brain's latest fNRI scan (mapLook): which skill each expert leans to, how strongly, and the
// all-rounders. None when the map is not for a brain of this shape.
#[derive(Clone, Debug)]
pub struct Look { pub skills: Vec<String>, pub name: String, pub top: Vec<Vec<i16>>, pub strength: Vec<Vec<f32>>, pub even: Vec<Vec<bool>> }
impl Look {
    pub fn from_map(m: &Value, experts: usize, layers: usize, kind: &str) -> Option<Look> {
        let n = |k: &str| m.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        if n("experts") != experts || n("layers") != layers || m.get("kind").and_then(|x| x.as_str()).unwrap_or("experts") != kind { return None; }
        let skills: Vec<String> = m.get("skills")?.as_array()?.iter().map(|s| s.get("label").and_then(|x| x.as_str()).unwrap_or("").chars().take(60).collect()).collect();
        if skills.is_empty() || skills.len() > 16 { return None; }
        let grid = |k: &str| -> Option<Vec<Vec<f64>>> {
            let a = m.get(k)?.as_array()?;
            if a.len() != layers { return None; }
            a.iter().map(|r| { let r = r.as_array()?; if r.len() != experts { return None; } Some(r.iter().map(|v| v.as_f64().unwrap_or(-1.0)).collect()) }).collect()
        };
        let (top, st, ev) = (grid("top")?, grid("strength")?, grid("even")?);
        let s_n = skills.len() as f64;
        Some(Look {
            skills, name: m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            top: top.iter().map(|r| r.iter().map(|&v| if v >= 0.0 && v < s_n && v.fract() == 0.0 { v as i16 } else { -1 }).collect()).collect(),
            strength: st.iter().map(|r| r.iter().map(|&v| (v / 100.0).clamp(0.0, 1.0) as f32).collect()).collect(),
            even: ev.iter().map(|r| r.iter().map(|&v| v > 0.0).collect()).collect(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Idle, Wait, Run }

#[derive(Clone, Debug)]
struct Filling { t0: f64, got: bool, guessed: bool, label: String }

// ---- the cube's state: what the page's createMindCube keeps, minus the drawing ----
pub struct State {
    pub shape: Option<Shape>,
    pub layout: Option<Layout>,
    pub look: Option<Look>,
    pub why: String,
    pub known: bool,
    pub any_loaded: bool,
    pub loading_now: String,
    pub load_pct: i32,
    pub reveal: f32,
    pub sweep: Option<Sweep>,
    pub going_in: bool,
    pub order_in: Vec<f32>,
    pub order_out: Vec<f32>,
    seed: u32,
    pub leaving: bool,
    next: Option<(Vec<Shape>, String)>,
    filling: Option<Filling>,
    load_ms: HashMap<String, f64>,
    pub phase: Phase,
    pub lights: Lights,
    pub replay: Option<Replay>,
    streamed: bool,
    last_frame: f64,
    pub load_style: LoadStyle,
    pub unload_style: UnloadStyle,
    pub still: bool,
    pub live: bool,
    pub gen: u64, // bumped whenever the shape, colours or styles change, so a drawing made from them is stale
    pub words: String,
}

impl Default for State { fn default() -> Self { Self::new() } }

impl State {
    pub fn new() -> Self {
        State {
            shape: None, layout: None, look: None, why: String::new(), known: false, any_loaded: false, loading_now: String::new(), load_pct: -1,
            reveal: 1.0, sweep: None, going_in: true, order_in: Vec::new(), order_out: Vec::new(), seed: 1, leaving: false, next: None,
            filling: None, load_ms: HashMap::new(), phase: Phase::Idle, lights: Lights::new(0, 0), replay: None, streamed: false, last_frame: f64::NEG_INFINITY,
            load_style: LoadStyle::Vase, unload_style: UnloadStyle::Drain, still: false, live: true, gen: 1, words: String::new(),
        }
    }

    pub fn thinking(&self) -> bool { self.phase != Phase::Idle }
    pub fn order(&self) -> Option<&[f32]> { let o = if self.going_in { &self.order_in } else { &self.order_out }; if o.is_empty() { None } else { Some(o) } }
    pub fn wave_on(&self) -> bool { if self.going_in { self.load_style == LoadStyle::Vase } else { self.unload_style == UnloadStyle::Drain } }

    fn reorder(&mut self) {
        if let Some(l) = &self.layout {
            self.order_in = load_order(self.load_style.order(), l.w, l.d, l.floors(), self.seed);
            self.order_out = load_order(self.unload_style.order(), l.w, l.d, l.floors(), self.seed);
        } else { self.order_in.clear(); self.order_out.clear(); }
        self.gen += 1;
    }
    pub fn set_styles(&mut self, load: LoadStyle, unload: UnloadStyle) {
        if load != self.load_style || unload != self.unload_style { self.load_style = load; self.unload_style = unload; self.reorder(); }
    }

    // Build the block (to 1) or take it apart (to 0) over ms; at once with animations off.
    pub fn sweep_to(&mut self, to: f32, ms: f64, now: f64) {
        if let Some(sw) = self.sweep.take() { self.reveal = sw.at(now); } // a sweep under way stops where it is now
        if to >= 1.0 && self.reveal <= 0.0 { self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223) | 1; self.reorder(); } // a new shuffle for Dissolve
        self.going_in = to >= self.reveal;
        if self.still || ms <= 0.0 || self.layout.is_none() { self.reveal = to; self.sweep = None; return; }
        self.sweep = Some(Sweep { from: self.reveal, to, t0: now, ms });
    }

    fn set_shape(&mut self, s: Shape) {
        self.layout = Some(Layout::of(s.experts, s.layers));
        self.lights = Lights::new(s.layers, s.experts);
        self.shape = Some(s);
        self.look = None;
        self.replay = None;
        self.streamed = false;
        self.reorder();
    }

    // The brain's empty shape, in one colour: built as a brain starts loading (or is found loaded).
    fn ready(&mut self, shapes: &[Shape], loading: &str, now: f64) -> bool {
        let Some(s) = shapes.iter().find(|x| x.label == loading).or(shapes.last()) else { return false };
        self.loading_now = loading.to_string();
        if self.shape.as_ref().is_some_and(|x| x.same(s)) { return true; }
        let s = s.clone();
        let label = s.label.clone();
        self.set_shape(s);
        self.leaving = false;
        self.filling = None;
        self.load_pct = -1;
        if self.still { self.reveal = 1.0; self.sweep = None; return true; }
        self.reveal = 0.0;
        if self.loading_now == label { // loading now: the block fills as the weights come in
            self.filling = Some(Filling { t0: now, got: false, guessed: false, label });
            self.sweep_to(FILL_START, FILL_STEP_MS, now);
        } else { self.sweep_to(1.0, self.load_style.ms(), now); }
        true
    }

    // Which brains are loaded changed: the block goes when its brain does, or builds when one comes.
    fn gone(&mut self, labels: &[String], shapes: Vec<Shape>, loading: &str, now: f64) {
        let Some(shape) = self.shape.clone() else { self.ready(&shapes, loading, now); return };
        let keep = labels.contains(&shape.label) || loading == shape.label;
        if keep && self.filling.is_some() && loading != shape.label { // loaded: the last of the block goes in
            if let Some(f) = self.filling.take() { let ms = (now - f.t0) * 1000.0; if ms > 300.0 && ms < 600000.0 { self.load_ms.insert(f.label, ms); } }
            self.load_pct = -1;
            self.sweep_to(1.0, FILL_DONE_MS, now);
        }
        if keep {
            if self.leaving { self.leaving = false; self.next = None; self.sweep_to(1.0, self.load_style.ms(), now); }
            self.loading_now = loading.to_string();
            return;
        }
        self.filling = None;
        self.load_pct = -1;
        self.leaving = true;
        self.next = Some((shapes, loading.to_string()));
        self.lights.clear();
        self.replay = None;
        self.sweep_to(0.0, self.unload_style.ms(), now);
        if self.sweep.is_none() { self.finish_leaving(now); }
    }

    fn finish_leaving(&mut self, now: f64) {
        self.leaving = false;
        self.shape = None;
        self.layout = None;
        self.look = None;
        self.lights = Lights::new(0, 0);
        self.reveal = 1.0;
        self.gen += 1;
        if let Some((shapes, loading)) = self.next.take() { self.ready(&shapes, &loading, now); }
    }

    // A shape from a trace: when it isn't the one up already, it takes over (built in, or at once for live picks).
    fn adopt(&mut self, t: &Value, build: bool, now: f64) -> bool {
        let Some(s) = Shape::from_json(&serde_json::json!({
            "label": t.get("label").and_then(|x| x.as_str()).unwrap_or("Bob"), "experts": t.get("experts"), "layers": t.get("layers"),
            "kind": t.get("kind"), "used": t.get("used") })) else { return false };
        if self.shape.as_ref().is_some_and(|x| x.experts == s.experts && x.layers == s.layers) { return true; }
        self.set_shape(s);
        self.leaving = false;
        self.next = None;
        self.filling = None;
        if build && !self.still { self.reveal = 0.0; self.sweep_to(1.0, self.load_style.ms(), now); } else { self.reveal = 1.0; self.sweep = None; }
        true
    }

    fn trace(&mut self, t: &Value, now: f64) {
        self.why.clear();
        if !self.adopt(t, true, now) { return; }
        let (experts, layers, kind) = { let s = self.shape.as_ref().unwrap(); (s.experts, s.layers, s.kind.clone()) };
        let look = t.get("map").and_then(|m| Look::from_map(m, experts, layers, &kind));
        if look.is_some() || self.look.is_some() { self.look = look; self.gen += 1; }
        let was = std::mem::replace(&mut self.streamed, false);
        if was || self.still { return; } // this reply already lit up live, word by word: no replay
        let rows: Vec<Vec<Vec<u32>>> = t.get("e").and_then(|e| e.as_array()).map(|a| a.iter().map(row_of).collect()).unwrap_or_default();
        let prompt = t.get("prompt").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        let from = prompt.saturating_sub(6).min(rows.len());
        if rows.len() > from {
            let start = self.sweep.map(|s| s.t0 + s.ms / 1000.0).unwrap_or(now).max(now); // once the block is built
            self.replay = Some(Replay { rows: rows[from..].to_vec(), next: 0, t0: start });
        }
    }

    fn part(&mut self, p: &Value, now: f64) {
        let fits = self.shape.as_ref().is_some_and(|s| Some(s.experts as u64) == p.get("experts").and_then(|x| x.as_u64()) && Some(s.layers as u64) == p.get("layers").and_then(|x| x.as_u64()));
        if !fits {
            if self.leaving || self.filling.is_some() { return; }
            if !self.adopt(p, false, now) { return; }
        }
        self.streamed = true;
        self.replay = None;
        if let Some(e) = p.get("e").and_then(|e| e.as_array()) { for r in e { let row = row_of(r); self.lights.feed_word(&row); } }
        if let Some(ws) = p.get("words").and_then(|w| w.as_array()) {
            for w in ws { if let Some(s) = w.as_str() { self.words.push_str(s); } }
            self.words = clean_words(&self.words, 60);
        }
    }

    pub fn on_event(&mut self, j: &Value, now: f64) {
        let ty = j.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let s = |k: &str| j.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        match ty {
            "cube" => { self.why = if j.get("ok").and_then(|x| x.as_bool()).unwrap_or(true) { String::new() } else { s("why") }; }
            "cube-brains" => {
                self.known = true;
                let labels: Vec<String> = j.get("labels").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                let loading = s("loading");
                self.any_loaded = !labels.is_empty() || !loading.is_empty();
                let shapes: Vec<Shape> = j.get("shapes").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(Shape::from_json).collect()).unwrap_or_default();
                self.gone(&labels, shapes, &loading, now);
            }
            "cube-load" => {
                let label = s("label");
                let ok = self.filling.as_ref().is_some_and(|f| f.label == label) && !self.leaving;
                if !ok { return; }
                if let Some(f) = self.filling.as_mut() { f.got = true; }
                self.load_pct = j.get("pct").and_then(|x| x.as_f64()).unwrap_or(0.0).clamp(0.0, 100.0).round() as i32;
                let to = fill_to(self.load_pct as f64);
                let cur = self.sweep.map_or(self.reveal, |s| s.at(now));
                if to > cur { self.sweep_to(to, FILL_STEP_MS, now); }
            }
            "start" => { self.phase = Phase::Wait; self.words.clear(); }
            "token" => { self.phase = Phase::Run; }
            "done" | "error" => { self.phase = Phase::Idle; if self.replay.is_none() { self.lights.end(); } }
            "status" => {
                let st = s("state");
                if st == "waking" || st == "loading" { return; }
                if st == "thinking" || st == "busy" { if self.phase == Phase::Idle { self.phase = Phase::Run; } }
                else { self.phase = Phase::Idle; if self.replay.is_none() { self.lights.end(); } }
            }
            "trace" if self.live => self.trace(j, now),
            "trace-part" if self.live => self.part(j, now),
            "quick-lost" => { self.phase = Phase::Idle; self.lights.clear(); self.replay = None; }
            _ => {}
        }
    }

    // Real experts switched on or off: the lit picture goes, the shape stays.
    pub fn set_live(&mut self, on: bool) { if on != self.live { self.live = on; self.lights.clear(); self.replay = None; self.streamed = false; } }

    // Move the clock on: the load in or out, the guess when the engine says nothing, the playback.
    pub fn tick(&mut self, now: f64) {
        let mut guess = None;
        if let Some(f) = self.filling.as_mut() {
            let el = (now - f.t0) * 1000.0;
            if !f.got && !f.guessed && el >= FILL_WAIT_MS { f.guessed = true; guess = Some((self.load_ms.get(&f.label).copied().unwrap_or(FILL_GUESS_MS) - el).max(FILL_STEP_MS)); }
        }
        if let Some(ms) = guess { self.sweep_to(1.0 - FILL_LAST, ms, now); }
        if let Some(sw) = self.sweep {
            self.reveal = sw.at(now);
            if sw.done(now) { self.sweep = None; if self.leaving && self.reveal <= 0.0 { self.finish_leaving(now); } }
        }
        if let Some(r) = self.replay.as_mut() {
            let due = r.due(now);
            while r.next < due { self.lights.feed_word(&r.rows[r.next]); r.next += 1; }
            if r.next >= r.rows.len() { self.replay = None; self.lights.end(); }
        }
    }

    // A frame of the lights, at most LIVE_FPS a second. Returns true when what is lit changed.
    pub fn frame_lights(&mut self, now: f64) -> bool {
        if !self.lights.news() || now - self.last_frame < 1.0 / LIVE_FPS - 1e-4 { return false; }
        self.last_frame = now;
        self.lights.frame()
    }

    // When the next frame is wanted, in seconds from now; None when nothing moves.
    pub fn next_frame(&self, now: f64) -> Option<f64> {
        if self.lights.news() { return Some((self.last_frame + 1.0 / LIVE_FPS - now).max(0.0)); }
        if self.replay.is_some() { return Some(1.0 / LIVE_FPS); }
        if self.sweep.is_some() { return Some(1.0 / IDLE_FPS); }
        if let Some(f) = &self.filling { if !f.got && !f.guessed { return Some(((f.t0 + FILL_WAIT_MS / 1000.0) - now).max(1.0 / IDLE_FPS)); } }
        None
    }

    // Lit experts can only show once the block is whole.
    pub fn show_lights(&self) -> bool { self.reveal >= 1.0 && !self.leaving }

    // The cube's state in a few plain words (cubeState), for the hover text and a screen reader.
    pub fn in_words(&self) -> String {
        let name = self.shape.as_ref().map(|s| format!(" ({})", s.label)).unwrap_or_default();
        if !self.why.is_empty() { return format!("Bob's brain cube: nothing to show for this brain. {}", self.why); }
        if self.leaving && self.shape.is_some() { return format!("Bob's brain cube{}: letting go of the brain.", name); }
        let Some(s) = &self.shape else { return if self.known && !self.any_loaded { "Bob's brain cube: no brain loaded.".into() } else { "Bob's brain cube: waiting for a brain.".into() } };
        let shape = format!(" {} floors of {} {}.", s.layers, s.experts, if s.kind == "neurons" { "neuron groups" } else { "experts" });
        if !self.loading_now.is_empty() && self.loading_now == s.label { return format!("Bob's brain cube{}: loading{}.{}", name, if self.load_pct >= 0 { format!(", {}% in", self.load_pct) } else { String::new() }, shape); }
        let lit = self.lights.lit().len();
        if !self.words.is_empty() && lit > 0 { return format!("Bob's brain cube{}: {} experts lit right now ({}).{}", name, lit, self.words.trim(), shape); }
        match self.phase {
            Phase::Wait => format!("Bob's brain cube{}: thinking.{}", name, shape),
            Phase::Run => format!("Bob's brain cube{}: answering.{}", name, shape),
            Phase::Idle => format!("Bob's brain cube{}: ready.{}{}", name, shape, if self.live { "" } else { " Real experts is off, so the cube rests as the brain's shape." }),
        }
    }
}

// The last words read or written, without the brain's own markers, for the hover text.
pub fn clean_words(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("<|") {
        out.push_str(&rest[..i]);
        match rest[i..].find("|>") { Some(j) => rest = &rest[i + j + 2..], None => { rest = ""; } }
    }
    out.push_str(rest);
    let out = out.replace("<think>", "").replace("</think>", "");
    let flat: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = flat.chars().count();
    if n > max { flat.chars().skip(n - max).collect() } else { flat }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn word(l0: &[u32], l1: &[u32]) -> Vec<Vec<u32>> { vec![l0.to_vec(), l1.to_vec()] }

    #[test]
    fn lit_on_first_frame_at_full_strength() {
        let mut lt = Lights::new(2, 8);
        lt.feed_word(&word(&[1, 2], &[5]));
        assert!(lt.frame());
        assert_eq!(lt.strength(0, 1), 1.0);
        assert_eq!(lt.strength(0, 2), 1.0);
        assert_eq!(lt.strength(1, 5), 1.0);
        assert_eq!(lt.strength(0, 3), 0.0);
    }

    #[test]
    fn dark_on_the_next_frame_it_is_not_picked() {
        let mut lt = Lights::new(2, 8);
        lt.feed_word(&word(&[1], &[5]));
        lt.frame();
        lt.feed_word(&word(&[2], &[5]));
        lt.frame();
        assert_eq!(lt.strength(0, 1), 0.0, "no fade, no trail");
        assert_eq!(lt.strength(0, 2), 1.0);
        assert_eq!(lt.strength(1, 5), 1.0);
    }

    #[test]
    fn every_pick_since_the_last_frame_shows() {
        let mut lt = Lights::new(2, 130);
        lt.feed_word(&word(&[1], &[]));
        lt.feed_word(&word(&[2], &[129]));
        lt.feed_word(&word(&[64], &[]));
        lt.frame();
        let lit: Vec<_> = lt.lit().to_vec();
        assert_eq!(lit, vec![(0, 1), (0, 2), (0, 64), (1, 129)]);
    }

    #[test]
    fn steady_when_picked_word_after_word() {
        let mut lt = Lights::new(2, 8);
        lt.feed_word(&word(&[3], &[4]));
        assert!(lt.frame());
        for _ in 0..5 {
            lt.feed_word(&word(&[3], &[4]));
            assert!(!lt.frame(), "the same picks: nothing changes, nothing to redraw");
            assert_eq!(lt.strength(0, 3), 1.0);
        }
        // a frame with no new word (the lantern swaying) keeps the newest word lit
        assert!(!lt.frame());
        assert_eq!(lt.strength(0, 3), 1.0);
    }

    #[test]
    fn dark_after_the_reply_ends_but_the_last_word_still_shows() {
        let mut lt = Lights::new(2, 8);
        lt.feed_word(&word(&[1], &[]));
        lt.end();
        lt.frame();
        assert_eq!(lt.strength(0, 1), 1.0, "picked since the last frame: shown");
        assert!(lt.news());
        lt.frame();
        assert_eq!(lt.strength(0, 1), 0.0);
        assert!(!lt.news());
    }

    #[test]
    fn out_of_range_picks_are_skipped() {
        let mut lt = Lights::new(1, 4);
        lt.feed_word(&[vec![9u32, 2]]);
        lt.feed_word(&[vec![1u32], vec![1u32]]);
        lt.frame();
        assert_eq!(lt.lit(), &[(0, 1), (0, 2)]);
    }

    #[test]
    fn state_frames_at_most_thirty_a_second() {
        let mut st = State::new();
        st.on_event(&json!({ "type": "trace-part", "experts": 8, "layers": 2, "e": [[[1], [2]]], "words": ["Hi"] }), 0.0);
        assert!(st.frame_lights(0.0));
        st.on_event(&json!({ "type": "trace-part", "experts": 8, "layers": 2, "e": [[[3], [2]]], "words": [" there"] }), 0.005);
        assert!(!st.frame_lights(0.005), "too soon after the last frame");
        assert!(st.next_frame(0.005).unwrap() > 0.0);
        st.on_event(&json!({ "type": "trace-part", "experts": 8, "layers": 2, "e": [[[4], [2]]], "words": ["!"] }), 0.010);
        assert!(!st.frame_lights(1.0 / 60.0), "still too soon at 30 a second");
        assert!(st.frame_lights(1.0 / 30.0));
        assert_eq!(st.lights.lit(), &[(0, 3), (0, 4), (1, 2)], "both words since the last frame, none missed");
    }

    #[test]
    fn layout_of_common_brains() {
        let a = Layout::of(128, 48);
        assert_eq!((a.w, a.d), (12, 12));
        assert!(a.fill);
        assert_eq!(a.core.iter().filter(|&&c| c).count(), 16);
        assert_eq!(a.expert_cell.len(), 128);
        // the grey block sits dead centre: cells (4..8, 4..8)
        assert!(a.core[4 * 12 + 4] && a.core[7 * 12 + 7] && !a.core[3 * 12 + 4]);
        let b = Layout::of(64, 24);
        assert_eq!((b.w, b.d, b.fill), (8, 8, false));
        let c = Layout::of(32, 24);
        assert_eq!((c.w, c.d), (6, 6));
        assert_eq!(c.core.iter().filter(|&&c| c).count(), 4);
        // every expert has its own cell
        let mut seen = std::collections::HashSet::new();
        for e in 0..128 { assert!(seen.insert(a.cell_of(e).unwrap())); }
    }

    #[test]
    fn layout_from_a_trace() {
        let mut st = State::new();
        st.on_event(&json!({ "type": "trace", "label": "Riker", "experts": 128, "layers": 48, "used": 8, "kind": "experts", "prompt": 0,
            "words": ["a"], "e": [[[1, 2]]] }), 0.0);
        let s = st.shape.as_ref().unwrap();
        assert_eq!((s.label.as_str(), s.experts, s.layers, s.used), ("Riker", 128, 48, 8));
        let l = st.layout.as_ref().unwrap();
        assert_eq!((l.w, l.d, l.floors()), (12, 12, 48));
        assert!(st.look.is_none(), "no scan map: one colour");
    }

    #[test]
    fn skill_colours_from_the_map() {
        let map = json!({ "experts": 2, "layers": 1, "kind": "experts", "name": "scan", "skills": [{ "id": "a", "label": "Maths" }],
            "top": [[0, -1]], "strength": [[80, 0]], "even": [[0, 0]] });
        let lk = Look::from_map(&map, 2, 1, "experts").unwrap();
        assert_eq!(lk.top, vec![vec![0, -1]]);
        assert!((lk.strength[0][0] - 0.8).abs() < 1e-6);
        assert!(Look::from_map(&map, 3, 1, "experts").is_none(), "a map for another shape is no use");
    }

    #[test]
    fn vase_shows_the_water_inside_the_wall() {
        let l = Layout::of(128, 48);
        let o = load_order(Order::Vase, l.w, l.d, l.floors(), 1);
        let v = visible(&l, Some(&o), 0.55, true);
        let inside_tops = v.iter().filter(|x| { let (cx, cz) = (x.i as usize % 12, x.i as usize / 12); x.faces & 1 != 0 && cx > 0 && cx < 11 && cz > 0 && cz < 11 }).count();
        let shining = v.iter().filter(|x| x.wave > 0.0).count();
        assert!(inside_tops > 50, "the water's surface: {} tops", inside_tops);
        assert!(shining > 20, "{} shining", shining);
    }

    #[test]
    fn a_turned_view_shows_the_sides_that_face_it() {
        let v = View::default();
        assert_eq!(v.sides(), (1, 1, 1), "the usual view: the +x and +z sides and the tops");
        let back = View::from_array(&v.to_array());
        assert!(back.m.iter().flatten().zip(v.m.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "the usual view is already straight");
        let half = v.dragged(200.0, 0.0); // half a turn round its own upright: the far sides, still from above
        assert_eq!(half.sides(), (-1, -1, 1));
        let over = v.dragged(0.0, 200.0); // half a turn over the top
        assert_eq!(over.sides().2, -1, "turned over, the bottoms face the viewer");
        let tipped = v.dragged(0.0, 50.0);
        assert!((tipped.m[0][0] - v.m[0][0]).abs() < 1e-5, "up and down keeps the screen's level");
        let a = View::default().dragged(10.0, 0.0);
        let near = [0.5f32, 0.5, 0.0];
        assert!(a.m[0].iter().zip(near).map(|(x, y)| x * y).sum::<f32>() > 0.0, "dragged right, the near corner moves right");
        // a long drag stays a proper rotation, and saves and loads
        let mut w = v;
        for i in 0..5000 { w = w.dragged((i % 7) as f32, (i % 5) as f32 - 2.0); }
        let m = w.m;
        for (a, b) in [(0, 1), (0, 2), (1, 2)] { assert!((0..3).map(|k| m[a][k] * m[b][k]).sum::<f32>().abs() < 1e-4); }
        assert_eq!(View::from_array(&w.to_array()).sides(), w.sides());
        assert_eq!(View::from_array(&[f32::NAN; 9]), View::default());
        assert_eq!(View::from_array(&[1.0, 2.0]), View::default());
    }

    #[test]
    fn from_the_far_side_the_far_faces_show_and_the_order_runs_the_other_way() {
        let l = Layout::of(64, 4);
        let near = visible_from(&l, None, 1.0, false, (1, 1, 1));
        let far = visible_from(&l, None, 1.0, false, (-1, -1, 1));
        assert_eq!(near.len(), far.len(), "the same number of blocks show from either corner");
        // from the far corner, cell 0 (the corner nearest it) shows all three faces on the top floor
        assert_eq!(far.iter().find(|x| x.f == 3 && x.i == 0).unwrap().faces, 7);
        assert_eq!(near.iter().find(|x| x.f == 3 && x.i == 0).unwrap().faces, 1);
        // far to near: the last block drawn is the corner nearest the viewer, on the top floor
        assert_eq!((far.last().unwrap().f, far.last().unwrap().i), (3, 0));
        assert_eq!((near.last().unwrap().f, near.last().unwrap().i), (3, 63));
        // from below, the bottom floor shows its bottoms and is drawn last
        let under = visible_from(&l, None, 1.0, false, (1, 1, -1));
        assert_eq!(under.len(), near.len());
        assert_eq!((under.last().unwrap().f, under.last().unwrap().i), (0, 63));
        assert_eq!(under.iter().find(|x| x.f == 0 && x.i == 27).unwrap().faces, 1, "a bottom in the middle shows only itself");
    }

    #[test]
    fn rest_shows_only_the_near_faces() {
        let l = Layout::of(64, 4); // 8 x 8 x 4, no centre block
        let v = visible(&l, None, 1.0, false);
        let shell = 8 * 8 * 4 - 7 * 7 * 3;
        assert_eq!(v.len(), shell);
        // a block in the middle of the top floor shows only its top; the near corner column shows all three faces
        assert_eq!(v.iter().find(|x| x.f == 3 && x.i == 3 * 8 + 3).unwrap().faces, 1);
        assert_eq!(v.iter().find(|x| x.f == 3 && x.i == 63).unwrap().faces, 7);
        assert_eq!(v.iter().find(|x| x.f == 0 && x.i == 63).unwrap().faces, 6);
    }

    #[test]
    fn load_orders_rank_every_place_once() {
        for o in [Order::Random, Order::Vase, Order::Erode] {
            let r = load_order(o, 6, 6, 5, 7);
            let mut s: Vec<f32> = r.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for (k, v) in s.iter().enumerate() { assert!((v - k as f32 / 180.0).abs() < 1e-6, "{:?}", o); }
        }
        // Vase: the outer wall of the first floor comes before anything inside it
        let r = load_order(Order::Vase, 6, 6, 5, 7);
        assert!(r[0] < r[6 + 1] && r[5] < r[2 * 6 + 2]);
        // the same seed, the same Dissolve
        assert_eq!(load_order(Order::Random, 4, 4, 3, 9), load_order(Order::Random, 4, 4, 3, 9));
    }

    #[test]
    fn sweep_progress() {
        let s = Sweep { from: 0.0, to: 1.0, t0: 10.0, ms: 2000.0 };
        assert_eq!(s.at(10.0), 0.0);
        assert!((s.at(11.0) - 0.5).abs() < 1e-6);
        assert_eq!(s.at(13.0), 1.0);
        assert!(!s.done(11.9) && s.done(12.0));
        let back = Sweep { from: 1.0, to: 0.0, t0: 0.0, ms: 1000.0 };
        assert!((back.at(0.25) - 0.75).abs() < 1e-6);
    }

    fn brains(labels: &[&str], loading: &str) -> Value {
        json!({ "type": "cube-brains", "labels": labels, "loading": loading,
            "shapes": [{ "label": "Riker", "experts": 32, "layers": 24, "kind": "experts", "used": 4 }] })
    }

    #[test]
    fn load_in_follows_the_weights_then_finishes() {
        let mut st = State::new();
        st.on_event(&brains(&[], "Riker"), 0.0);
        assert_eq!(st.reveal, 0.0);
        st.tick(0.35);
        assert!((st.reveal - FILL_START).abs() < 1e-6);
        st.on_event(&json!({ "type": "cube-load", "label": "Riker", "pct": 50 }), 0.5);
        st.tick(0.5 + FILL_STEP_MS / 1000.0);
        assert!((st.reveal - fill_to(50.0)).abs() < 1e-6);
        assert!(st.in_words().contains("50% in"));
        st.on_event(&brains(&["Riker"], ""), 1.0);
        st.tick(1.0 + FILL_DONE_MS / 1000.0);
        assert_eq!(st.reveal, 1.0);
        assert!(st.sweep.is_none());
        assert!(st.next_frame(2.0).is_none(), "at rest nothing is drawn");
    }

    #[test]
    fn frequent_load_reports_still_move_the_fill() {
        let mut st = State::new();
        st.on_event(&brains(&[], "Riker"), 0.0);
        for i in 0..30 { let t = i as f64 * 0.05; st.on_event(&json!({ "type": "cube-load", "label": "Riker", "pct": t * 40.0 }), t); st.tick(t); }
        assert!(st.reveal > 0.3, "every report starts from where the fill is now, so it never stalls ({})", st.reveal);
    }

    #[test]
    fn load_in_guesses_when_the_engine_says_nothing() {
        let mut st = State::new();
        st.on_event(&brains(&[], "Riker"), 0.0);
        st.tick(1.6);
        let sw = st.sweep.expect("fills by the guess");
        assert!((sw.to - (1.0 - FILL_LAST)).abs() < 1e-6);
        st.tick(1.6 + 20.0);
        assert!((st.reveal - (1.0 - FILL_LAST)).abs() < 1e-6);
    }

    #[test]
    fn found_loaded_builds_in_the_load_style() {
        let mut st = State::new();
        st.on_event(&brains(&["Riker"], ""), 0.0);
        assert_eq!(st.sweep.unwrap().ms, VASE_IN_MS);
        st.tick(1.6);
        assert!((st.reveal - 0.5).abs() < 1e-3);
        st.tick(3.2);
        assert_eq!(st.reveal, 1.0);
    }

    #[test]
    fn load_out_drains_then_the_cube_is_gone() {
        let mut st = State::new();
        st.on_event(&brains(&["Riker"], ""), 0.0);
        st.tick(10.0);
        st.on_event(&json!({ "type": "cube-brains", "labels": [], "loading": "", "shapes": [] }), 20.0);
        assert!(st.leaving);
        assert!(!st.going_in);
        st.tick(21.1);
        assert!((st.reveal - 0.5).abs() < 1e-3);
        assert!(st.shape.is_some());
        st.tick(22.3);
        assert!(st.shape.is_none() && !st.leaving);
        assert!(st.in_words().contains("no brain loaded"));
    }

    #[test]
    fn still_jumps_straight_there() {
        let mut st = State::new();
        st.still = true;
        st.on_event(&brains(&["Riker"], ""), 0.0);
        assert_eq!(st.reveal, 1.0);
        assert!(st.sweep.is_none());
        st.on_event(&json!({ "type": "cube-brains", "labels": [], "loading": "", "shapes": [] }), 1.0);
        assert!(st.shape.is_none());
    }

    #[test]
    fn an_older_engine_plays_back_the_finished_reply() {
        let mut st = State::new();
        st.on_event(&brains(&["Riker"], ""), 0.0);
        st.tick(5.0);
        st.on_event(&json!({ "type": "trace", "label": "Riker", "experts": 32, "layers": 24, "prompt": 0, "words": ["a", "b"], "e": [[[1]], [[2]]] }), 10.0);
        st.tick(10.0);
        assert!(st.frame_lights(10.0));
        assert_eq!(st.lights.lit(), &[(0, 1)]);
        st.tick(10.04);
        st.frame_lights(10.04);
        assert_eq!(st.lights.lit(), &[(0, 2)]);
        st.frame_lights(10.5);
        assert!(st.lights.lit().is_empty(), "the playback is over: dark");
    }

    #[test]
    fn a_streamed_reply_is_not_played_again() {
        let mut st = State::new();
        st.on_event(&json!({ "type": "trace-part", "experts": 8, "layers": 2, "e": [[[1], [2]]] }), 0.0);
        st.frame_lights(0.0);
        st.on_event(&json!({ "type": "done" }), 0.1);
        st.on_event(&json!({ "type": "trace", "experts": 8, "layers": 2, "prompt": 0, "e": [[[1], [2]]] }), 0.2);
        assert!(st.replay.is_none());
        st.frame_lights(0.3);
        assert!(st.lights.lit().is_empty());
    }

    #[test]
    fn words_lose_the_markers() {
        assert_eq!(clean_words("<|im_start|>Hello <think>there</think>  friend", 60), "Hello there friend");
        assert_eq!(clean_words("abcdef", 3), "def");
    }
}
