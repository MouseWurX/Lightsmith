// Bob's brain cube (fNRI, "live experts") for quick view, off by default (BOB_QUICK_CUBE=1 turns it on): the cube of
// his brain from his page (public/mind-cube.js, public/watch-view.js), hanging in a lantern. One block per expert,
// every layer a floor; it builds itself as a brain loads (Dissolve, or Vase then fill), comes apart as it's let go
// (Drain or Erode), and lights up with the experts he really uses, word by word, as he writes.
//
// The owner's picks (Dec 2 2026): the cube itself is the lantern, with nothing round it (no cage, roof, foot, ring or
// chain), and lit experts are see-through glass. The lantern sways gently while Bob thinks and hangs still with
// animation off. Live experts are strictly real time (cube/logic.rs Lights): lit at full strength on the first frame
// after the engine uses one, dark on the next frame that shows a newer word without it; softening is only in how a lit
// block looks (shading, a halo), never in timing. Real blocks: a lit top and two shaded sides.
//
// Cheap on the processor (quick view draws with no graphics card, and the brain has the graphics card's memory): the
// cube is one picture, put together by hand (Comp). The resting cube and the ring are drawn once, only redrawn
// when they change (a new brain, a load in or out, a resize), with only the faces that can be seen. Every lit block
// has the same shape, so it is drawn once per colour, halo included, and copied into place for each lit expert. A new
// word costs a copy of the resting cube, a few hundred small copies and one picture handed to the window, which draws
// it as a single quad. The sway moves that quad in whole pixels (the lantern stays upright). Frames: at
// most 30 a second while words stream (each shows every pick since the last, so none is missed and each goes dark on
// the next frame without it), 28 while only the lantern sways or a load runs, none at rest, minimised or hidden.
//
// Hooking it up (main.rs is not changed here). The crate's lib target holds this module, so main.rs needs one line,
//     use bob_quick::cube::Cube;
// then a `cube: Cube` (Cube::from_env()) in App, events fed with `self.cube.on_event(&ev)` where it drains self.rx,
// `self.cube.ui(ui, ACCENT, still)` in the space it should fill, and its stream opened at `cube.events_path()`
// (bob_talk::net::Bob::listen_at) instead of /api/events, which still carries every chat event.
// `from_env` also keeps the cube's hand-turning settings in a small file of its own (`saved_path`).
pub mod logic;

use egui::epaint::{Mesh, WHITE_UV};
use egui::{pos2, vec2, Color32, Pos2, Rect, Sense, Shape, Ui, UiBuilder};
use logic::{Layout, LoadStyle, State, UnloadStyle, View, SKILL_LOOKS};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const C30: f32 = 0.866_025_4;
const LIT_GLASS: f32 = 0.25; // how solid a lit expert is: below 1 so the ones behind it show through
const GREY: (u8, u8, u8) = (0x8a, 0x8f, 0x98);
const ZOOM_MIN: f32 = 0.5;
const ZOOM_MAX: f32 = 3.0;
const SWAY_DEG: f32 = 2.2; // how far the lantern swings each way while he thinks
const SWAY_S: f64 = 3.4; // one swing there and back, in seconds

pub struct Cube {
    pub st: State,
    on: bool,
    t0: Instant,
    pub one_colour: bool,
    pub halo: bool,
    pub lines: f32,
    sway_amp: f32,
    sway_t: f64,
    last: f64,
    lit_gen: u64,
    ticker: Option<Ticker>,
    lit_t: f64,
    pub next_in: Option<f64>, // seconds until the next frame it asked for; None at rest
    back: Option<Key>, // the resting cube, drawn once into `comp`'s pictures
    comp: Comp,        // the cube as one picture: resting cube and lit blocks, put together by hand
    lit: Option<(Key, u64, f32, Color32)>,
    pub stats: Stats,
    // Turning and zooming by hand (off by default; BOB_QUICK_CUBE_TURN=1 or the menu turns it on): drag left and
    // right to turn it, up and down to tip it toward or away, the mouse wheel to zoom; "Reset fNRI Orientation" in
    // its menu (a click on the cube opens it) puts both back. With a settings file (`from_env` or `with_saved`), the
    // option, the view and the zoom are kept there and set again on the next run; the view and zoom only while the
    // option is on, and Reset saves them back to the start.
    pub turnable: bool,
    pub view: View,
    pub zoom: f32,
    saved: Option<PathBuf>,
    saved_as: Option<([u32; 10], bool)>, // what the file holds now, so it is written only when something changed
}

// The cube's settings file: quick-cube.json in BOB_QUICK_CUBE_FILE if set, else the computer's settings folder
// (Windows %APPDATA%\Lightsmith, Mac ~/Library/Application Support/Lightsmith, Linux $XDG_CONFIG_HOME/lightsmith or
// ~/.config/lightsmith). The keys are passed in (`env`), so tests never read the real computer's.
pub fn saved_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let get = |k: &str| env(k).filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    if let Some(f) = get("BOB_QUICK_CUBE_FILE") { return Some(f); }
    let dir = if cfg!(windows) {
        get("APPDATA")?.join("Lightsmith")
    } else if cfg!(target_os = "macos") {
        get("HOME")?.join("Library").join("Application Support").join("Lightsmith")
    } else {
        get("XDG_CONFIG_HOME").or_else(|| get("HOME").map(|h| h.join(".config")))?.join("lightsmith")
    };
    Some(dir.join("quick-cube.json"))
}

// What the settings file holds. Anything missing or broken reads as the start (option off, default view, zoom 1).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Saved { pub turnable: bool, pub view: View, pub zoom: f32 }
impl Default for Saved { fn default() -> Self { Saved { turnable: false, view: View::default(), zoom: 1.0 } } }
impl Saved {
    pub fn from_json(v: &Value) -> Saved {
        let view = v.get("view").and_then(Value::as_array)
            .and_then(|a| a.iter().map(|x| x.as_f64().map(|f| f as f32)).collect::<Option<Vec<f32>>>())
            .map(|a| View::from_array(&a)).unwrap_or_default();
        // from_array squares the view up again, which can move the start view by a hair; snap it back, so Reset
        // stays greyed out after a run that ended at the start
        let d = View::default().to_array();
        let view = if view.to_array().iter().zip(d).all(|(a, b)| (a - b).abs() < 1e-5) { View::default() } else { view };
        let zoom = v.get("zoom").and_then(Value::as_f64).map(|z| z as f32).filter(|z| z.is_finite()).map_or(1.0, |z| z.clamp(ZOOM_MIN, ZOOM_MAX));
        Saved { turnable: v.get("turnable").and_then(Value::as_bool).unwrap_or(false), view, zoom }
    }
    pub fn to_json(&self) -> Value {
        serde_json::json!({ "turnable": self.turnable, "view": self.view.to_array(), "zoom": self.zoom })
    }
    pub fn read(path: &Path) -> Saved {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
            .map(|v| Saved::from_json(&v)).unwrap_or_default()
    }
    // Written beside the file and then moved into place, so a crash never leaves half a file.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) { std::fs::create_dir_all(d)?; }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.to_json()).unwrap_or_default())?;
        std::fs::rename(&tmp, path)
    }
}

// How much the last frames cost, for the preview and measurements.
#[derive(Default, Clone, Copy, Debug)]
pub struct Stats { pub back_builds: u64, pub lit_builds: u64, pub back_verts: usize, pub lit_verts: usize, pub frames: u64 }

#[derive(Clone, Copy, PartialEq, Debug)]
struct Key { rect: [u32; 4], ppp: u32, accent: Color32, gen: u64, reveal: u32, one: bool, lines: u32, halo: bool, view: [u32; 10] }

impl Default for Cube { fn default() -> Self { Self::new() } }

impl Cube {
    // Off: draws nothing and asks for no stream. `from_env` or `set_on` turns it on.
    pub fn new() -> Self {
        Cube { st: State::new(), on: false, t0: Instant::now(), one_colour: false, halo: true, lines: 0.5, sway_amp: 0.0, sway_t: 0.0, last: 0.0, lit_gen: 0, ticker: None, lit_t: f64::NEG_INFINITY, next_in: None,
            back: None, comp: Comp::default(), lit: None, stats: Stats::default(), turnable: false, view: View::default(), zoom: 1.0, saved: None, saved_as: None }
    }
    // Keeps the hand-turning option, the view and the zoom in `path` (read now, written as they change).
    pub fn with_saved(mut self, path: PathBuf) -> Self {
        let s = Saved::read(&path);
        self.turnable |= s.turnable;
        if self.turnable { self.view = s.view; self.zoom = s.zoom; }
        self.saved_as = Some((self.view_bits(), self.turnable));
        self.saved = Some(path);
        self
    }
    // On when BOB_QUICK_CUBE=1 (off by default, like everything new).
    pub fn from_env() -> Self {
        let mut c = Self::new();
        c.on = std::env::var("BOB_QUICK_CUBE").is_ok_and(|v| v.trim() == "1");
        c.turnable = std::env::var("BOB_QUICK_CUBE_TURN").is_ok_and(|v| v.trim() == "1");
        match saved_path(&|k| std::env::var(k).ok()) { Some(p) => c.with_saved(p), None => c }
    }
    pub fn set_on(&mut self, on: bool) { self.on = on; }
    pub fn is_on(&self) -> bool { self.on }
    // The caller opens /api/events?cube=1&live=1 while this is true (only then does Bob ask the engine for its picks,
    // which slows his writing a little).
    pub fn wants_live(&self) -> bool { self.on && self.st.live }
    pub fn events_path(&self) -> &'static str {
        if !self.on { "/api/events" } else if self.st.live { "/api/events?cube=1&live=1" } else { "/api/events?cube=1" }
    }
    fn now(&self) -> f64 { self.t0.elapsed().as_secs_f64() }

    // Every event from the stream: trace, trace-part, cube, cube-brains, cube-load, start, token, done, error, status.
    pub fn on_event(&mut self, ev: &Value) { let now = self.now(); self.on_event_at(ev, now); }
    pub fn on_event_at(&mut self, ev: &Value, now: f64) { if self.on { self.st.on_event(ev, now); } }

    // Paints the lantern and the cube in all the space given, and asks for the next frame only when something moves.
    pub fn ui(&mut self, ui: &mut Ui, accent: Color32, still: bool) -> egui::Response {
        let now = self.now();
        self.ui_at(ui, accent, still, now)
    }

    pub fn ui_at(&mut self, ui: &mut Ui, accent: Color32, still: bool, now: f64) -> egui::Response {
        let mut size = ui.available_size();
        if !size.y.is_finite() { size.y = size.x * 1.15; }
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        if !self.on || rect.width() < 24.0 || rect.height() < 24.0 { return resp; }
        if self.turnable { self.handle(ui, &resp); }
        egui::Popup::menu(&resp).at_pointer_fixed().show(|ui| self.menu(ui)); // a click on the cube opens its menu
        if !resp.dragged() { self.save(); } // a turn is saved once the drag ends
        self.stats.frames += 1;
        self.st.still = still;
        self.st.tick(now);
        if self.st.frame_lights(now) { self.lit_gen += 1; self.lit_t = now; }
        // the sway: eases in as he starts thinking and settles when he stops; none at all with animation off
        let dt = (now - self.last).clamp(0.0, 0.25);
        self.last = now;
        let want = if self.st.thinking() && !still && self.st.shape.is_some() { 1.0 } else { 0.0 };
        if still { self.sway_amp = 0.0; } else if self.sway_amp < want { self.sway_amp = (self.sway_amp + dt as f32 / 1.2).min(1.0); } else if self.sway_amp > want { self.sway_amp = (self.sway_amp - dt as f32 / 1.6).max(0.0); }
        if self.sway_amp > 0.0 { self.sway_t += dt; } else { self.sway_t = 0.0; }
        // the swing moves in steps of 1/28 s, so frames in between (new words at 30 frames a second) leave the lantern where it is and
        // only the lit blocks are drawn again
        let st_ = (self.sway_t * logic::IDLE_FPS).floor() / logic::IDLE_FPS;
        let amp = (self.sway_amp * 28.0).round() / 28.0;
        let angle = amp * SWAY_DEG.to_radians() * (std::f64::consts::TAU * st_ / SWAY_S).sin() as f32;

        let ppp = ui.ctx().pixels_per_point();
        let g = Geo::new(rect, self.view, self.zoom);
        // The lantern swings on its chain and stays upright (as one hung from a ring does), moved in whole pixels: the
        // pictures are then copied, not resampled, and a frame where it hasn't moved a pixel is the very same picture.
        let reach = g.p(0.5, 0.5, 0.5).y - g.hang.y;
        let dx = (reach * angle.sin() * ppp).round() / ppp;
        let key = Key {
            rect: [rect.min.x.to_bits(), rect.min.y.to_bits(), rect.max.x.to_bits(), rect.max.y.to_bits()], ppp: ppp.to_bits(), accent,
            gen: self.st.gen, reveal: self.st.reveal.to_bits(), one: self.one_colour || self.st.look.is_none(), lines: self.lines.to_bits(), halo: self.halo, view: self.view_bits(),
        };
        let aa = 1.0 / ppp;
        let bkey = Key { lines: 0, halo: false, ..key };
        let mut rebuilt = false;
        if self.back.is_some_and(|b| b.view != bkey.view || b.rect != bkey.rect) { self.comp.sprites.clear(); } // a new shape of block
        if self.back != Some(bkey) {
            let m = self.build_back(&g, accent, key.one, aa);
            self.stats.back_builds += 1;
            self.stats.back_verts = m.vertices.len();
            self.comp.set_base(&m, &Mesh::default(), ppp, rect);
            self.back = Some(bkey);
            rebuilt = true;
        }
        if rebuilt || self.lit.as_ref().is_none_or(|l| l.0 != key || l.1 != self.lit_gen) {
            let (blocks, links, share, lamp) = self.lit_blocks(&g, accent, key.one);
            self.comp.compose(ui.ctx(), &blocks, &links, self.halo);
            self.stats.lit_builds += 1;
            self.stats.lit_verts = blocks.len();
            self.lit = Some((key, self.lit_gen, share, lamp));
        }

        // the lamplight behind it all: brighter the more of the cube is lit, with no easing
        // (in steps of an eighth, so it changes only now and then while he writes: a changed glow redraws a large area)
        let (share, lamp) = self.lit.as_ref().map(|l| ((l.2 * 8.0).round() / 8.0, l.3)).unwrap_or((0.0, accent));
        let rest = if self.st.shape.is_some() { 0.10 * self.st.reveal } else { 0.03 };
        let mut glow = Mesh::default();
        let a = ((rest + 0.35 * share).min(0.5) * 40.0).round() / 40.0; // in small steps, so a near-equal frame is the same picture
        fan(&mut glow, g.p(0.5, 0.5, 0.5), g.s * 1.45, with_alpha(lamp, a));
        // the whole cube, lit blocks included: one picture on one quad, cheap to move while it sways
        let mut back = Mesh::default();
        if let Some(tex) = &self.comp.tex {
            let at = self.comp.rect();
            // The window renderer knows a cached piece by its shape, not by its picture, so each new picture moves the
            // quad's texture corner by a millionth (nothing to see); otherwise it would keep showing the old one.
            let hair = (self.comp.version % 2) as f32 * 1e-6;
            if at.width() > 0.0 { back = Mesh::with_texture(tex.id()); back.add_rect_with_uv(at, Rect::from_min_max(pos2(hair, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        }

        let base = rect.intersect(ui.clip_rect());
        let layers: [Arc<Mesh>; 2] = [Arc::new(glow), Arc::new(back)];
        for (k, m) in layers.into_iter().enumerate() {
            if m.vertices.is_empty() { continue; }
            let painter = ui.painter().with_clip_rect(base.shrink(0.002 * (k + 1) as f32)); // its own clip: its own cached primitive
            if k == 1 && dx != 0.0 { // the glow is the room's light and stays put
                let mut r = (*m).clone();
                r.translate(vec2(dx, 0.0));
                painter.add(Shape::mesh(r));
            } else { painter.add(Shape::Mesh(m)); }
        }

        // the menu, a small button in the corner
        let br = Rect::from_min_size(pos2(rect.right() - 30.0, rect.top() + 2.0), vec2(28.0, 22.0));
        ui.scope_builder(UiBuilder::new().max_rect(br), |ui| { ui.menu_button("...", |ui| self.menu(ui)).response.on_hover_text("The brain cube's choices"); });

        // the next frame: only when something moves, and never while minimised
        let mut next = self.st.next_frame(now);
        // while words stream fast, the swing rides on their frames (no extra ones); otherwise it asks for 28 a second
        let words_flowing = now - self.lit_t < 0.06; // words faster than about 17 a second
        if (self.sway_amp > 0.0 || want > 0.0 && !still) && !words_flowing { next = Some(next.map_or(1.0 / logic::IDLE_FPS, |n| n.min(1.0 / logic::IDLE_FPS))); }
        if (self.sway_amp > 0.0 || want > 0.0 && !still) && words_flowing && next.is_none() { next = Some((0.06 - (now - self.lit_t)).max(0.0)); }
        let minimised = ui.ctx().input(|i| i.viewport().minimized.unwrap_or(false));
        self.next_in = next;
        let ticker = self.ticker.get_or_insert_with(|| Ticker::new(ui.ctx().clone()));
        ticker.at(if minimised { None } else { next.map(|n| Instant::now() + Duration::from_secs_f64(n)) });
        resp.on_hover_text(self.st.in_words())
    }

    // Drag to turn, the wheel to zoom (a press that barely moves is a click, and opens the menu).
    fn handle(&mut self, ui: &Ui, resp: &egui::Response) {
        if resp.dragged() {
            let d = resp.drag_delta();
            if d != vec2(0.0, 0.0) { self.view = self.view.dragged(d.x, d.y); }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel != 0.0 { self.zoom = (self.zoom * (wheel / 200.0).exp()).clamp(ZOOM_MIN, ZOOM_MAX); }
        }
    }
    fn view_bits(&self) -> [u32; 10] {
        let a = self.view.to_array();
        [a[0].to_bits(), a[1].to_bits(), a[2].to_bits(), a[3].to_bits(), a[4].to_bits(), a[5].to_bits(), a[6].to_bits(), a[7].to_bits(), a[8].to_bits(), self.zoom.to_bits()]
    }

    // Writes the settings file when the option, the view or the zoom changed since it was last written.
    fn save(&mut self) {
        let Some(path) = &self.saved else { return };
        let now = (self.view_bits(), self.turnable);
        if self.saved_as == Some(now) { return; }
        self.saved_as = Some(now);
        let s = Saved { turnable: self.turnable, view: self.view, zoom: self.zoom };
        let _ = s.write(path);
    }

    fn menu(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.turnable, "Turn and zoom by hand").on_hover_text("Drag the cube left and right to turn it, up and down to tip it, and use the mouse wheel to zoom.");
        if ui.add_enabled(self.view != View::default() || self.zoom != 1.0, egui::Button::new("Reset fNRI Orientation")).clicked() { self.view = View::default(); self.zoom = 1.0; ui.close(); }
        ui.separator();
        let mut live = self.st.live;
        if ui.checkbox(&mut live, "Real experts").on_hover_text("Light up the experts Bob really uses, as he writes. His replies come a little slower while it's on.").changed() { self.st.set_live(live); }
        if self.st.look.is_some() {
            ui.separator();
            ui.radio_value(&mut self.one_colour, false, "Skill colours");
            ui.radio_value(&mut self.one_colour, true, "One colour");
        }
        ui.separator();
        let (mut li, mut lo) = (self.st.load_style, self.st.unload_style);
        ui.label("Load in");
        for s in LoadStyle::ALL { ui.radio_value(&mut li, s, s.label()); }
        ui.label("Load out");
        for s in UnloadStyle::ALL { ui.radio_value(&mut lo, s, s.label()); }
        self.st.set_styles(li, lo);
        ui.separator();
        ui.checkbox(&mut self.halo, "Halo round lit experts");
        ui.add(egui::Slider::new(&mut self.lines, 0.0..=1.0).text("Lines between floors"));
        ui.separator();
        ui.label(egui::RichText::new(self.st.in_words()).small());
    }

    fn rest_colour(&self, lay: &Layout, f: usize, i: usize, accent: Color32, one: bool) -> (Color32, f32) {
        let e = lay.cell_expert[i];
        if e < 0 { return (rgb(GREY), 0.16); }
        if one { return (accent, 0.16); }
        let Some(lk) = &self.st.look else { return (accent, 0.16) };
        let top = lk.top.get(f).and_then(|r| r.get(e as usize)).copied().unwrap_or(-1);
        if top < 0 { return (rgb(GREY), 0.05); } // never picked
        let st = lk.strength[f][e as usize];
        (rgb(SKILL_LOOKS[top as usize % 16]), 0.08 + 0.22 * (st * 1.6).min(1.0))
    }

    fn lit_colour(&self, f: usize, e: usize, accent: Color32, one: bool) -> Color32 {
        if one { return accent; }
        match &self.st.look {
            Some(lk) => { let t = lk.top.get(f).and_then(|r| r.get(e)).copied().unwrap_or(-1); if t < 0 { Color32::from_rgb(235, 240, 242) } else { rgb(SKILL_LOOKS[t as usize % 16]) } }
            None => accent,
        }
    }

    // The resting cube: rebuilt only when it changes.
    fn build_back(&self, g: &Geo, accent: Color32, one: bool, aa: f32) -> Mesh {
        let mut m = Mesh::default();
        let (Some(lay), true) = (&self.st.layout, self.st.reveal > 0.0) else { return m };
        let order = if self.st.reveal < 1.0 { self.st.order() } else { None };
        let vis = logic::visible_from(lay, order, self.st.reveal, self.st.wave_on(), g.sides);
        let cell_px = g.s * C30 * 2.0 / lay.w.max(lay.d) as f32;
        let edges = cell_px >= 6.0;
        for v in vis {
            let (f, i) = (v.f as usize, v.i as usize);
            let (c, a) = self.rest_colour(lay, f, i, accent, one);
            let [top, vs, us] = g.block(lay, i % lay.w, i / lay.w, f, false);
            let edge = if edges { Some(with_alpha(c, (a * 1.9).min(0.4))) } else { None };
            let side_edges = edges && g.s / lay.floors() as f32 >= 4.0;
            // only the faces no neighbouring block covers: clear glass, not layer on layer
            let sa = (a * 1.4).min(0.3); // the sides a touch more solid than the top, so it reads as a block
            if v.faces & 4 != 0 { poly(&mut m, &us, with_alpha(shade(c, 0.62), sa), if side_edges { edge } else { None }, aa); }
            if v.faces & 2 != 0 { poly(&mut m, &vs, with_alpha(shade(c, 0.82), sa), if side_edges { edge } else { None }, aa); }
            if v.faces & 1 != 0 { poly(&mut m, &top, with_alpha(c, a), edge, aa); }
            if v.wave > 0.0 { // the water's surface, shining as it pours in or drains
                poly(&mut m, &top, with_alpha(c, 0.9 * v.wave), None, aa);
                poly(&mut m, &top, with_alpha(Color32::WHITE, 0.4 * v.wave), None, aa);
            }
        }
        m
    }

    // The experts lit right now (each block's top, +v and +u sides and its colour, far to near) and the lines between
    // floors (each lit block to the nearest lit one on the floor below, brighter as the signal climbs).
    #[allow(clippy::type_complexity)]
    fn lit_blocks(&self, g: &Geo, accent: Color32, one: bool) -> (Vec<([[Pos2; 4]; 3], Color32)>, Vec<(Pos2, Pos2, Color32)>, f32, Color32) {
        let (Some(lay), Some(shape)) = (&self.st.layout, &self.st.shape) else { return (vec![], vec![], 0.0, accent) };
        if !self.st.show_lights() || !self.st.live { return (vec![], vec![], 0.0, accent); }
        let lit = self.st.lights.lit();
        if lit.is_empty() { return (vec![], vec![], 0.0, accent); }
        let mut blocks: Vec<(f32, usize, usize, usize, Color32)> = Vec::with_capacity(lit.len());
        let mut tally: Vec<(Color32, u32)> = Vec::new();
        for &(f, e) in lit {
            let (f, e) = (f as usize, e as usize);
            let Some((x, z)) = lay.cell_of(e) else { continue };
            let c = self.lit_colour(f, e, accent, one);
            match tally.iter_mut().find(|t| t.0 == c) { Some(t) => t.1 += 1, None => tally.push((c, 1)) }
            let depth = (g.sides.0 * x as i32 + g.sides.1 * z as i32 + g.sides.2 * f as i32) as f32; // far to near along every axis
            blocks.push((depth, x, z, f, c));
        }
        blocks.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut links = Vec::new();
        if self.lines > 0.0 {
            let mut prev: Vec<Pos2> = Vec::new();
            let mut by_floor: Vec<Vec<Pos2>> = vec![Vec::new(); lay.floors()];
            for &(_, x, z, f, _) in &blocks { let [top, _, _] = g.block(lay, x, z, f, true); by_floor[f].push(centre(&top)); }
            for (f, pts) in by_floor.iter().enumerate() {
                if pts.is_empty() { continue; }
                let a = 0.6 * self.lines * (0.2 + 0.8 * f as f32 / lay.floors().max(2) as f32);
                let col = Color32::from_rgba_unmultiplied(230, 236, 238, (a * 255.0) as u8);
                for q in pts {
                    if let Some(p) = prev.iter().min_by(|a, b| a.distance_sq(*q).partial_cmp(&b.distance_sq(*q)).unwrap_or(std::cmp::Ordering::Equal)) { links.push((*p, *q, col)); }
                }
                prev = pts.clone();
            }
        }
        let per = (shape.layers * shape.used.max(1)) as f32;
        let share = (blocks.len() as f32 / per).min(1.0);
        let lamp = tally.iter().max_by_key(|t| t.1).map(|t| t.0).unwrap_or(accent);
        (blocks.into_iter().map(|(_, x, z, f, c)| (g.block(lay, x, z, f, true), c)).collect(), links, share, lamp)
    }
}

struct Geo { s: f32, ox: f32, oy: f32, hang: Pos2, m: [[f32; 3]; 3], sides: (i32, i32, i32) }
impl Geo {
    fn new(r: Rect, view: View, zoom: f32) -> Geo {
        let s = (r.width() / 2.3).min(r.height() / 2.3).max(4.0) * zoom;
        let oy = r.center().y; // the cube alone, in the middle of its space
        Geo { s, ox: r.center().x, oy, hang: pos2(r.center().x, r.top()), m: view.m, sides: view.sides() }
    }
    // A point of the cube (u, v across, w up, each 0 to 1) on the screen, turned round its middle by the view. In the
    // usual view each axis is as long on screen as the cube's height was before it could turn (s times sqrt 1.5).
    fn p(&self, u: f32, v: f32, w: f32) -> Pos2 {
        let q = [u - 0.5, v - 0.5, w - 0.5];
        let k = self.s * 1.224_744_9;
        let d = |r: [f32; 3]| r[0] * q[0] + r[1] * q[1] + r[2] * q[2];
        pos2(self.ox + k * d(self.m[0]), self.oy - k * d(self.m[1]))
    }
    // A block's top (or bottom), its v side and its u side that face the viewer. Lit blocks fill a touch more of their cell.
    fn block(&self, lay: &Layout, x: usize, z: usize, f: usize, lit: bool) -> [[Pos2; 4]; 3] {
        let (w, d, fl) = (lay.w as f32, lay.d as f32, lay.floors() as f32);
        let gap = if lit { 0.06 } else { 0.09 };
        let (u0, u1) = ((x as f32 + gap) / w, (x as f32 + 1.0 - gap) / w);
        let (v0, v1) = ((z as f32 + gap) / d, (z as f32 + 1.0 - gap) / d);
        let (w0, w1) = (f as f32 / fl, (f as f32 + if lit { 0.8 } else { 0.72 }) / fl);
        let wt = if self.sides.2 > 0 { w1 } else { w0 };
        let vs = if self.sides.1 > 0 { v1 } else { v0 };
        let us = if self.sides.0 > 0 { u1 } else { u0 };
        [
            [self.p(u0, v0, wt), self.p(u1, v0, wt), self.p(u1, v1, wt), self.p(u0, v1, wt)],
            [self.p(u0, vs, w0), self.p(u1, vs, w0), self.p(u1, vs, w1), self.p(u0, vs, w1)],
            [self.p(us, v0, w0), self.p(us, v1, w0), self.p(us, v1, w1), self.p(us, v0, w1)],
        ]
    }
}

fn rgb(c: (u8, u8, u8)) -> Color32 { Color32::from_rgb(c.0, c.1, c.2) }
fn with_alpha(c: Color32, a: f32) -> Color32 { let [r, g, b, _] = c.to_srgba_unmultiplied(); Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8) }
fn shade(c: Color32, k: f32) -> Color32 { let [r, g, b, a] = c.to_srgba_unmultiplied(); Color32::from_rgba_unmultiplied((r as f32 * k) as u8, (g as f32 * k) as u8, (b as f32 * k) as u8, a) }
fn centre(p: &[Pos2; 4]) -> Pos2 { pos2((p[0].x + p[1].x + p[2].x + p[3].x) / 4.0, (p[0].y + p[1].y + p[2].y + p[3].y) / 4.0) }

// A soft round light: the colour at the middle, fading to nothing at the rim.
fn fan(m: &mut Mesh, c: Pos2, r: f32, col: Color32) {
    let n = 20u32;
    let base = m.vertices.len() as u32;
    m.colored_vertex(c, col);
    let mid = col.gamma_multiply(0.4);
    for i in 0..n { let a = i as f32 / n as f32 * std::f32::consts::TAU; m.colored_vertex(c + vec2(a.cos(), a.sin()) * r * 0.45, mid); }
    for i in 0..n { let a = i as f32 / n as f32 * std::f32::consts::TAU; m.colored_vertex(c + vec2(a.cos(), a.sin()) * r, Color32::TRANSPARENT); }
    for i in 0..n {
        let j = (i + 1) % n;
        m.add_triangle(base, base + 1 + i, base + 1 + j);
        m.add_triangle(base + 1 + i, base + 1 + n + i, base + 1 + j);
        m.add_triangle(base + 1 + j, base + 1 + n + i, base + 1 + n + j);
    }
}

// The next frame, asked for at the right moment by a small sleeping thread. egui_software_backend 0.0.3 draws a frame
// as soon as any repaint is asked for, whatever the delay given (request_repaint_after(1/28 s) became hundreds of
// frames a second), so the delay is kept here and egui is only asked when it's due. Nothing due: the thread sleeps.
struct Ticker { due: Arc<(std::sync::Mutex<(Option<Instant>, bool)>, std::sync::Condvar)> }
impl Ticker {
    fn new(ctx: egui::Context) -> Ticker {
        let due = Arc::new((std::sync::Mutex::new((None::<Instant>, false)), std::sync::Condvar::new()));
        let d2 = due.clone();
        std::thread::spawn(move || {
            let (lock, cv) = &*d2;
            let Ok(mut g) = lock.lock() else { return };
            loop {
                if g.1 { return; } // the cube is gone
                match g.0 {
                    None => { g = match cv.wait(g) { Ok(g) => g, Err(_) => return }; }
                    Some(t) => {
                        let now = Instant::now();
                        if t <= now { g.0 = None; ctx.request_repaint(); continue; }
                        g = match cv.wait_timeout(g, t - now) { Ok(r) => r.0, Err(_) => return };
                    }
                }
            }
        });
        Ticker { due }
    }
    fn at(&self, t: Option<Instant>) {
        let (lock, cv) = &*self.due;
        if let Ok(mut g) = lock.lock() { if g.0 != t { g.0 = t; cv.notify_one(); } }
    }
}
impl Drop for Ticker {
    fn drop(&mut self) { let (lock, cv) = &*self.due; if let Ok(mut g) = lock.lock() { g.1 = true; cv.notify_one(); } }
}

// A plain filled quad, no soft edge.
fn quad(m: &mut Mesh, p: &[Pos2; 4], col: Color32) {
    let base = m.vertices.len() as u32;
    for q in p { m.colored_vertex(*q, col); }
    m.add_triangle(base, base + 1, base + 2);
    m.add_triangle(base, base + 2, base + 3);
}

// A soft light round a shape: the colour at its edge, fading to nothing `grow` times as far out.
fn soft(m: &mut Mesh, pts: &[Pos2; 4], grow: f32, col: Color32) {
    let c = centre(pts);
    let base = m.vertices.len() as u32;
    for p in pts { m.colored_vertex(*p, col); }
    for p in pts { m.colored_vertex(c + (*p - c) * grow, Color32::TRANSPARENT); }
    m.add_triangle(base, base + 1, base + 2);
    m.add_triangle(base, base + 2, base + 3);
    for i in 0..4u32 { let j = (i + 1) % 4; m.add_triangle(base + i, base + 4 + i, base + j); m.add_triangle(base + j, base + 4 + i, base + 4 + j); }
}

// The cube put together by hand, as one picture, so the window's renderer draws a single quad instead of hundreds of
// triangles. The resting cube and the cage's front bars are drawn once (by the same software renderer, into pictures
// of their own) and kept. Each lit block is the same shape, so it is drawn once per colour as a small picture (a
// sprite) and then copied into place for every lit expert: a copy, not a redraw. A new word costs one copy of the
// resting cube, a few hundred small copies, the front bars and one picture handed to the window; nothing else.
#[derive(Default)]
struct Comp {
    r: Option<egui_software_backend::EguiSoftwareRender>,
    min: Pos2,
    ppp: f32,
    w: usize,
    h: usize,
    base: Vec<[u8; 4]>,          // the resting cube, premultiplied
    front: Vec<(u32, [u8; 4])>,  // the cage's front bars: only the pixels they cover
    out: Vec<[u8; 4]>,
    sprites: Vec<(SpriteKey, Sprite)>,
    tex: Option<egui::TextureHandle>,
    version: u64, // counts new pictures (see `ui_at`: the window renderer must be told the picture changed)
}

#[derive(Clone, Copy, PartialEq)]
struct SpriteKey { col: Color32, halo: bool, size: [i32; 3], ppp: u32 } // (the cache is emptied when the view turns)
// (a block's sprite carries its own halo, so each lit expert is one copy)
struct Sprite { w: usize, h: usize, off: egui::Vec2, px: Vec<[u8; 4]>, rows: Vec<(u16, u16)> } // rows: where each row has ink

const WHITE_TEX: egui::TextureId = egui::TextureId::User(0x0b0b_c0be);

fn bounds(m: &Mesh) -> Rect { let mut b = Rect::NOTHING; for v in &m.vertices { b.extend_with(v.pos); } b }

impl Comp {
    fn rect(&self) -> Rect {
        if self.w == 0 { Rect::NOTHING } else { Rect::from_min_size(self.min, vec2(self.w as f32 / self.ppp, self.h as f32 / self.ppp)) }
    }

    // `mesh` drawn into a w x h picture whose top left corner is `min`.
    fn raster(&mut self, mesh: &Mesh, min: Pos2, w: usize, h: usize, ppp: f32) -> Vec<[u8; 4]> {
        let mut buf = vec![[0u8; 4]; w * h];
        if mesh.vertices.is_empty() { return buf; }
        let mut delta = egui::TexturesDelta::default();
        if self.r.is_none() {
            self.r = Some(egui_software_backend::EguiSoftwareRender::new(egui_software_backend::ColorFieldOrder::Rgba).with_caching(false));
            delta.set.push((WHITE_TEX, egui::epaint::ImageDelta::full(egui::ColorImage::new([1, 1], vec![Color32::WHITE]), egui::TextureOptions::NEAREST)));
        }
        let mut m = mesh.clone();
        m.translate(-min.to_vec2());
        m.texture_id = WHITE_TEX;
        let prim = egui::ClippedPrimitive { clip_rect: Rect::from_min_size(Pos2::ZERO, vec2(w as f32 / ppp, h as f32 / ppp)), primitive: egui::epaint::Primitive::Mesh(m) };
        if let Some(r) = self.r.as_mut() { r.render(&mut egui_software_backend::BufferMutRef::new(&mut buf, w, h), &[prim], &delta, ppp); }
        buf
    }

    // A new resting cube (a new brain, a step of a load, a resize): drawn once, with the cage's front bars kept apart.
    fn set_base(&mut self, back: &Mesh, front: &Mesh, ppp: f32, clip: Rect) {
        let b = bounds(back).union(bounds(front)).intersect(clip); // zoomed in, only the part in the space is drawn
        if !b.is_positive() { self.w = 0; return; }
        let min = pos2((b.min.x * ppp).floor() / ppp, (b.min.y * ppp).floor() / ppp);
        let (w, h) = (((b.max.x - min.x) * ppp).ceil() as usize + 2, ((b.max.y - min.y) * ppp).ceil() as usize + 2);
        if w > 8192 || h > 8192 { self.w = 0; return; }
        if self.ppp != ppp { self.sprites.clear(); }
        (self.min, self.ppp, self.w, self.h) = (min, ppp, w, h);
        self.base = self.raster(back, min, w, h, ppp);
        let f = self.raster(front, min, w, h, ppp);
        self.front = f.iter().enumerate().filter(|(_, p)| p[3] > 0).map(|(i, p)| (i as u32, *p)).collect();
    }

    // The picture of one lit block, with its halo when `halo`, in one colour, made the first time it's needed.
    fn sprite(&mut self, block: &[[Pos2; 4]; 3], col: Color32, halo: bool) -> usize {
        let ppp = self.ppp;
        let top = block[0];
        let q = |v: f32| (v * ppp * 16.0).round() as i32; // the block's size, to a sixteenth of a pixel
        let key = SpriteKey { col, halo, size: [q(top[1].x - top[0].x), q(top[2].y - top[0].y), q(block[1][0].y - block[1][3].y)], ppp: ppp.to_bits() };
        if let Some(i) = self.sprites.iter().position(|s| s.0 == key) { return i; }
        let mut m = Mesh::default();
        if halo { soft(&mut m, &top, 1.75, with_alpha(col, 0.2)); }
        {
            let [top, vs, us] = *block;
            // see-through glass (owner, Dec 2 2026): lit experts deeper in show through the nearer ones
            quad(&mut m, &us, with_alpha(shade(col, 0.6), LIT_GLASS)); // the sides are a few pixels tall: no soft edge needed
            quad(&mut m, &vs, with_alpha(shade(col, 0.8), LIT_GLASS));
            poly(&mut m, &top, with_alpha(col.lerp_to_gamma(Color32::WHITE, 0.3), LIT_GLASS + 0.1), None, 1.0 / ppp);
        }
        let b = bounds(&m);
        let min = pos2((b.min.x * ppp).floor() / ppp, (b.min.y * ppp).floor() / ppp);
        let (w, h) = (((b.max.x - min.x) * ppp).ceil() as usize + 1, ((b.max.y - min.y) * ppp).ceil() as usize + 1);
        let px = self.raster(&m, min, w, h, ppp);
        // where the block's first corner falls in the picture: every other block is placed by its own first corner
        let rows = (0..h).map(|y| {
            let r = &px[y * w..(y + 1) * w];
            match (r.iter().position(|p| p[3] > 0), r.iter().rposition(|p| p[3] > 0)) { (Some(a), Some(b)) => (a as u16, b as u16 + 1), _ => (0, 0) }
        }).collect();
        self.sprites.push((key, Sprite { w, h, off: (top[0] - min) * ppp, px, rows }));
        self.sprites.len() - 1
    }

    // The cube as it looks now: the resting cube, the halos, the lines between floors, the lit blocks, the front bars.
    fn compose(&mut self, ctx: &egui::Context, blocks: &[([[Pos2; 4]; 3], Color32)], links: &[(Pos2, Pos2, Color32)], halo: bool) {
        if self.w == 0 { return; }
        let (w, h, min, ppp) = (self.w, self.h, self.min, self.ppp);
        let mut out = std::mem::take(&mut self.out);
        out.clear();
        out.extend_from_slice(&self.base);
        let place = |p: Pos2, off: egui::Vec2| (((p.x - min.x) * ppp - off.x).round() as i32, ((p.y - min.y) * ppp - off.y).round() as i32);
        for (a, b, c) in links { line(&mut out, w, h, (*a - min) * ppp, (*b - min) * ppp, c.gamma_multiply(0.8)); }
        for (b, c) in blocks { let i = self.sprite(b, *c, halo); let s = &self.sprites[i].1; let (x, y) = place(b[0][0], s.off); blit(&mut out, w, h, s, x, y); }
        for &(i, p) in &self.front { over(&mut out[i as usize], p); }
        let img = egui::ColorImage::new([w, h], out.iter().map(|p| Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3])).collect());
        match self.tex.as_mut() {
            Some(t) => t.set(img, egui::TextureOptions::NEAREST),
            None => self.tex = Some(ctx.load_texture("bob-brain-cube", img, egui::TextureOptions::NEAREST)),
        }
        self.out = out;
        self.version += 1;
    }
}

// `s` over `d`, both premultiplied.
#[inline]
fn over(d: &mut [u8; 4], s: [u8; 4]) {
    if s[3] == 255 { *d = s; return; }
    let ia = 255 - s[3] as u32;
    for k in 0..4 { let t = d[k] as u32 * ia + 128; d[k] = (s[k] as u32 + ((t + (t >> 8)) >> 8)).min(255) as u8; }
}

fn blit(out: &mut [[u8; 4]], w: usize, h: usize, s: &Sprite, x: i32, y: i32) {
    for sy in 0..s.h as i32 {
        let dy = y + sy;
        if dy < 0 || dy >= h as i32 { continue; }
        let (r0, r1) = s.rows[sy as usize];
        let (x0, x1) = ((r0 as i32).max(-x), (r1 as i32).min(w as i32 - x));
        if x0 >= x1 { continue; }
        let srow = &s.px[(sy as usize * s.w)..][x0 as usize..x1 as usize];
        let drow = &mut out[(dy as usize * w + (x + x0) as usize)..][..srow.len()];
        // no branches, so the compiler can do several pixels at once (premultiplied colours never pass 255)
        for (d, p) in drow.iter_mut().zip(srow) {
            let ia = 255 - p[3] as u16;
            for k in 0..4 { let t = d[k] as u16 * ia + 128; d[k] = p[k].wrapping_add(((t + (t >> 8)) >> 8) as u8); }
        }
    }
}

// A one-pixel line from a to b (in pixels), each step blended over what is there.
fn line(out: &mut [[u8; 4]], w: usize, h: usize, a: egui::Vec2, b: egui::Vec2, col: Color32) {
    let d = b - a;
    let n = d.x.abs().max(d.y.abs()).ceil().max(1.0) as i32;
    let p = col.to_array();
    for i in 0..=n {
        let q = a + d * (i as f32 / n as f32);
        let (x, y) = (q.x.round() as i32, q.y.round() as i32);
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h { over(&mut out[y as usize * w + x as usize], p); }
    }
}

// A filled convex shape with a soft edge one pixel wide (egui's own way, done once here so it can be cached). With
// `edge`, that pixel is the edge's colour instead: a fine outline for free.
fn poly(m: &mut Mesh, pts: &[Pos2], fill: Color32, edge: Option<Color32>, aa: f32) {
    let n = pts.len();
    if n < 3 || (fill.a() == 0 && edge.is_none_or(|e| e.a() == 0)) { return; }
    let c = pts.iter().fold(vec2(0.0, 0.0), |s, p| s + p.to_vec2()) / n as f32;
    let out = |a: Pos2, b: Pos2| -> Option<egui::Vec2> {
        let d = b - a;
        let l = d.length();
        if l < 1e-5 { return None; }
        let nn = vec2(d.y, -d.x) / l;
        let mid = (a.to_vec2() + b.to_vec2()) * 0.5 - c;
        Some(if nn.dot(mid) < 0.0 { -nn } else { nn })
    };
    let base = m.vertices.len() as u32;
    let mut offs = Vec::with_capacity(n);
    for i in 0..n {
        let (p0, p1, p2) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let o = match (out(p0, p1), out(p1, p2)) {
            (Some(a), Some(b)) => { let s = a + b; let sl = s.length(); if sl < 1e-4 { a } else { let mi = s / sl; mi / mi.dot(a).max(0.4) } }
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => vec2(0.0, 0.0),
        };
        offs.push(o * (aa * 0.5));
    }
    for i in 0..n { m.vertices.push(egui::epaint::Vertex { pos: pts[i] - offs[i], uv: WHITE_UV, color: fill }); }
    for i in 1..n as u32 - 1 { m.add_triangle(base, base + i, base + i + 1); }
    let ring = edge.unwrap_or(fill);
    for i in 0..n { m.vertices.push(egui::epaint::Vertex { pos: pts[i] - offs[i], uv: WHITE_UV, color: ring }); }
    for i in 0..n { m.vertices.push(egui::epaint::Vertex { pos: pts[i] + offs[i], uv: WHITE_UV, color: Color32::TRANSPARENT }); }
    let (r0, r1) = (base + n as u32, base + 2 * n as u32);
    for i in 0..n as u32 {
        let j = (i + 1) % n as u32;
        m.add_triangle(r0 + i, r1 + i, r0 + j);
        m.add_triangle(r0 + j, r1 + i, r1 + j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(c: &mut Cube, ctx: &egui::Context, t: f64, still: bool) -> egui::FullOutput {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(260.0, 300.0))), ..Default::default() };
        ctx.run_ui(input, |ui| { c.ui_at(ui, Color32::from_rgb(79, 163, 173), still, t); })
    }

    #[test]
    fn off_by_default() {
        let c = Cube::new();
        assert!(!c.is_on() && !c.wants_live());
        assert_eq!(c.events_path(), "/api/events");
    }

    #[test]
    fn at_rest_the_cube_is_built_once_and_asks_for_no_frames() {
        let mut c = Cube::new();
        c.set_on(true);
        assert_eq!(c.events_path(), "/api/events?cube=1&live=1");
        c.on_event_at(&json!({ "type": "cube-brains", "labels": ["Riker"], "loading": "", "shapes": [{ "label": "Riker", "experts": 128, "layers": 48, "used": 8 }] }), 0.0);
        let ctx = egui::Context::default();
        frame(&mut c, &ctx, 10.0, false);
        let built = c.stats.back_builds;
        for i in 0..5 { let out = frame(&mut c, &ctx, 11.0 + i as f64, false); assert!(c.next_in.is_none(), "nothing moves: no frame asked for"); assert!(out.viewport_output.values().all(|v| v.repaint_delay > Duration::from_secs(1))); }
        assert_eq!(c.stats.back_builds, built, "the resting cube is not rebuilt");
        assert!(c.stats.back_verts > 0);
    }

    #[test]
    fn frames_at_28_while_it_sways_and_none_with_animation_off() {
        let mut c = Cube::new();
        c.set_on(true);
        c.on_event_at(&json!({ "type": "cube-brains", "labels": ["Riker"], "loading": "", "shapes": [{ "label": "Riker", "experts": 32, "layers": 24, "used": 4 }] }), 0.0);
        c.on_event_at(&json!({ "type": "start" }), 9.0);
        let ctx = egui::Context::default();
        frame(&mut c, &ctx, 10.0, false);
        frame(&mut c, &ctx, 10.1, false);
        assert!((c.next_in.unwrap() - 1.0 / 28.0).abs() < 1e-9);
        frame(&mut c, &ctx, 10.2, true);
        assert!(c.next_in.is_none(), "still: it hangs still and asks for nothing");
        // a word while it sways: the next frame at most 1/60 s away
        c.on_event_at(&json!({ "type": "trace-part", "experts": 32, "layers": 24, "e": [[[1]]] }), 10.25);
        c.on_event_at(&json!({ "type": "trace-part", "experts": 32, "layers": 24, "e": [[[2]]] }), 10.255);
        frame(&mut c, &ctx, 10.26, false);
        assert!(c.next_in.is_some());
    }

    #[test]
    fn a_new_word_rebuilds_only_the_lit_blocks() {
        let mut c = Cube::new();
        c.set_on(true);
        c.on_event_at(&json!({ "type": "cube-brains", "labels": ["Riker"], "loading": "", "shapes": [{ "label": "Riker", "experts": 32, "layers": 24, "used": 4 }] }), 0.0);
        let ctx = egui::Context::default();
        frame(&mut c, &ctx, 10.0, true);
        let (b, l) = (c.stats.back_builds, c.stats.lit_builds);
        c.on_event_at(&json!({ "type": "trace-part", "experts": 32, "layers": 24, "e": [[[1, 2], [3]]] }), 10.01);
        frame(&mut c, &ctx, 10.02, true);
        assert_eq!(c.stats.back_builds, b);
        assert_eq!(c.stats.lit_builds, l + 1);
        assert!(c.stats.lit_verts > 0);
        assert_eq!(c.st.lights.lit().len(), 3);
    }

    // A settings file of its own in the system's temp folder, so the real computer's is never read or written. The
    // folder is removed when the test ends, passed or failed.
    struct TempFile(PathBuf);
    impl TempFile {
        fn new(tag: &str) -> TempFile {
            let d = std::env::temp_dir().join(format!("lightsmith-cube-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            TempFile(d.join("settings").join("quick-cube.json"))
        }
    }
    impl Drop for TempFile { fn drop(&mut self) { let _ = std::fs::remove_dir_all(self.0.parent().unwrap().parent().unwrap()); } }
    fn turned_cube(c: &mut Cube, ctx: &egui::Context) {
        c.set_on(true);
        frame(c, ctx, 1.0, true);
        c.view = View::default().dragged(40.0, -15.0);
        c.zoom = 1.7;
        frame(c, ctx, 1.1, true);
    }

    #[test]
    fn the_view_and_zoom_come_back_on_the_next_run() {
        let t = TempFile::new("back");
        let f = t.0.clone();
        let ctx = egui::Context::default();
        let mut c = Cube::new().with_saved(f.clone());
        assert!(!c.turnable && !f.exists(), "off by default, and nothing is written until something changes");
        c.turnable = true;
        turned_cube(&mut c, &ctx);
        let v = c.view;
        let again = Cube::new().with_saved(f.clone());
        assert!(again.turnable);
        assert_eq!(again.view.to_array(), v.to_array());
        assert_eq!(again.zoom, 1.7);
    }

    #[test]
    fn with_the_option_off_the_saved_view_is_not_used() {
        let t = TempFile::new("off");
        let f = t.0.clone();
        Saved { turnable: false, view: View::default().dragged(30.0, 0.0), zoom: 2.0 }.write(&f).unwrap();
        let c = Cube::new().with_saved(f.clone());
        assert!(!c.turnable);
        assert_eq!((c.view, c.zoom), (View::default(), 1.0));
    }

    #[test]
    fn reset_puts_the_saved_values_back_to_the_start() {
        let t = TempFile::new("reset");
        let f = t.0.clone();
        let ctx = egui::Context::default();
        let mut c = Cube::new().with_saved(f.clone());
        c.turnable = true;
        turned_cube(&mut c, &ctx);
        assert_ne!(Saved::read(&f).view, View::default());
        // what the menu's Reset fNRI Orientation does, then the frame that saves it
        c.view = View::default();
        c.zoom = 1.0;
        frame(&mut c, &ctx, 1.2, true);
        let s = Saved::read(&f);
        assert_eq!((s.turnable, s.view, s.zoom), (true, View::default(), 1.0));
        let again = Cube::new().with_saved(f.clone());
        assert_eq!((again.view, again.zoom), (View::default(), 1.0));
    }

    #[test]
    fn a_broken_or_odd_file_reads_as_the_start() {
        let t = TempFile::new("broken");
        let f = t.0.clone();
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "not json").unwrap();
        assert_eq!(Saved::read(&f), Saved::default());
        std::fs::write(&f, r#"{ "turnable": true, "view": [1, 2], "zoom": 40 }"#).unwrap();
        let s = Saved::read(&f);
        assert_eq!((s.turnable, s.view, s.zoom), (true, View::default(), ZOOM_MAX));
        std::fs::write(&f, "\u{feff}{ \"turnable\": true, \"zoom\": 0.1 }").unwrap();
        assert_eq!(Saved::read(&f).zoom, ZOOM_MIN);
        assert_eq!(Saved::read(&f.with_file_name("missing.json")), Saved::default());
    }

    #[test]
    fn the_settings_path_comes_from_the_keys_given() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string());
        assert_eq!(saved_path(&env(&[("BOB_QUICK_CUBE_FILE", "x/c.json"), ("HOME", "h"), ("APPDATA", "a")])), Some(PathBuf::from("x/c.json")));
        assert_eq!(saved_path(&env(&[])), None);
        let p = saved_path(&env(&[("HOME", "h"), ("APPDATA", "a"), ("XDG_CONFIG_HOME", "")])).unwrap();
        assert!(p.ends_with(Path::new("Lightsmith").join("quick-cube.json")) || p.ends_with(Path::new("lightsmith").join("quick-cube.json")));
        assert!(p.starts_with(if cfg!(windows) { "a" } else { "h" }));
    }
}
