// A picture of the brain cube with no window: three lanterns drawn by the same software renderer quick view uses
// (at rest, lit live as Bob writes, and filling as a brain loads), written as a PPM picture, plus how long a frame
// takes on this processor. Made-up picks (128 experts, 48 floors, 8 a word), nothing read from the computer.
//
//   cargo run --release --example cube_preview -- out.ppm
use bob_quick::cube::{logic::View, Cube};
use egui::{pos2, vec2, Color32, Rect};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use serde_json::{json, Value};
use std::time::Instant;

const ACCENT: Color32 = Color32::from_rgb(79, 163, 173);
const BG: Color32 = Color32::from_rgb(10, 13, 15);

struct Rnd(u64);
impl Rnd { fn next(&mut self) -> u64 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); self.0 >> 33 } }

fn brains(loading: bool) -> Value {
    json!({ "type": "cube-brains", "labels": if loading { json!([]) } else { json!(["Riker"]) }, "loading": if loading { "Riker" } else { "" },
        "shapes": [{ "label": "Riker", "experts": 128, "layers": 48, "kind": "experts", "used": 8 }] })
}
fn word(r: &mut Rnd) -> Value { json!((0..48).map(|_| (0..8).map(|_| r.next() % 128).collect::<Vec<_>>()).collect::<Vec<_>>()) }
fn map(r: &mut Rnd) -> Value {
    json!({ "experts": 128, "layers": 48, "kind": "experts", "name": "preview", "skills": [{ "id": "a", "label": "Coding" }, { "id": "b", "label": "Maths" }, { "id": "c", "label": "Writing" }, { "id": "d", "label": "Facts" }],
        "top": (0..48).map(|_| (0..128).map(|_| (r.next() % 5) as i64 - 1).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "strength": (0..48).map(|_| (0..128).map(|_| r.next() % 100).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "even": (0..48).map(|_| (0..128).map(|_| 0).collect::<Vec<_>>()).collect::<Vec<_>>() })
}

struct Scene { cubes: [Cube; 3], rnd: Rnd }
impl Scene {
    fn new() -> Self {
        let mut s = Scene { cubes: [Cube::new(), Cube::new(), Cube::new()], rnd: Rnd(7) };
        for c in &mut s.cubes { c.set_on(true); }
        s.cubes[0].on_event_at(&brains(false), 0.0);
        s.cubes[1].on_event_at(&brains(false), 0.0);
        let m = map(&mut s.rnd);
        s.cubes[1].on_event_at(&json!({ "type": "trace", "label": "Riker", "experts": 128, "layers": 48, "used": 8, "kind": "experts", "prompt": 0, "words": [], "e": [], "map": m }), 3.5);
        s.cubes[1].on_event_at(&json!({ "type": "start" }), 3.6);
        s.cubes[1].on_event_at(&json!({ "type": "token" }), 3.7);
        s.cubes[2].on_event_at(&brains(true), 4.0);
        s
    }
    fn step(&mut self, t: f64) {
        let w = word(&mut self.rnd);
        self.cubes[1].on_event_at(&json!({ "type": "trace-part", "label": "Riker", "experts": 128, "layers": 48, "used": 8, "kind": "experts", "from": 0, "prompt": 0, "words": [" word"], "e": [w] }), t);
        if t >= 4.0 { self.cubes[2].on_event_at(&json!({ "type": "cube-load", "label": "Riker", "pct": ((t - 4.0) * 40.0).min(100.0) }), t); }
    }
}

fn run(ctx: &egui::Context, r: &mut EguiSoftwareRender, buf: &mut [[u8; 4]], w: usize, h: usize, t: f64, ui_fn: &mut dyn FnMut(&mut egui::Ui)) {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(w as f32, h as f32))), ..Default::default() };
    let _ = t;
    let out = ctx.run_ui(input, |ui| ui_fn(ui));
    let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
    let mut b = BufferMutRef::new(buf, w, h);
    r.render(&mut b, &prims, &out.textures_delta, out.pixels_per_point);
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "cube-preview.ppm".into());
    let (w, h) = (960usize, 440usize);
    let ctx = egui::Context::default();
    ctx.set_visuals({ let mut v = egui::Visuals::dark(); v.panel_fill = BG; v });
    let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut buf = vec![[0u8; 4]; w * h];
    let mut sc = Scene::new();
    let titles = ["At rest", "Live: the experts in use now", "Loading: Vase, then fill"];
    let mut t = 3.0;
    while t < 5.62 {
        sc.step(t);
        let tt = t;
        let cubes = &mut sc.cubes;
        run(&ctx, &mut r, &mut buf, w, h, t, &mut |ui| {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show_inside(ui, |ui| {
                for (k, c) in cubes.iter_mut().enumerate() {
                    let cell = Rect::from_min_size(pos2(k as f32 * 320.0, 0.0), vec2(320.0, h as f32));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(cell.shrink(16.0)), |ui| {
                        ui.vertical_centered(|ui| ui.label(egui::RichText::new(titles[k]).color(Color32::from_rgb(200, 210, 214))));
                        c.ui_at(ui, ACCENT, false, tt);
                    });
                }
            });
        });
        t += 1.0 / 60.0;
    }
    let mut ppm = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for p in &buf { ppm.extend_from_slice(&p[..3]); }
    std::fs::write(&path, ppm).expect("write the picture");
    eprintln!("wrote {}", path);
    // The same three, turned by hand (drag to turn, the wheel to zoom): a little round, over the top, from below.
    let views = [View::default().dragged(60.0, 0.0), View::default().dragged(110.0, 40.0), View::default().dragged(30.0, 150.0)];
    for (c, v) in sc.cubes.iter_mut().zip(views) { c.view = v; }
    sc.cubes[2].zoom = 0.8;
    let tt = t;
    let cubes = &mut sc.cubes;
    run(&ctx, &mut r, &mut buf, w, h, t, &mut |ui| {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show_inside(ui, |ui| {
            for (k, c) in cubes.iter_mut().enumerate() {
                let cell = Rect::from_min_size(pos2(k as f32 * 320.0, 0.0), vec2(320.0, h as f32));
                ui.scope_builder(egui::UiBuilder::new().max_rect(cell.shrink(16.0)), |ui| {
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new(["Turned a little", "Turned and tipped", "From below, zoomed out"][k]).color(Color32::from_rgb(200, 210, 214))));
                    c.ui_at(ui, ACCENT, true, tt);
                });
            }
        });
    });
    let turned = path.replace(".ppm", "-turned.ppm");
    let mut ppm = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for p in &buf { ppm.extend_from_slice(&p[..3]); }
    std::fs::write(&turned, ppm).expect("write the picture");
    eprintln!("wrote {}", turned);
    for c in sc.cubes.iter_mut() { c.view = View::default(); c.zoom = 1.0; }
    for (k, c) in sc.cubes.iter().enumerate() { eprintln!("cube {}: {:?} reveal {:.3} pct {}", k, c.stats, c.st.reveal, c.st.load_pct); }

    // How long a frame takes in quick view's own window size, while words stream at 60 a second and the lantern sways.
    let (w, h) = (520usize, 760usize);
    let ctx = egui::Context::default();
    let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut buf = vec![[0u8; 4]; w * h];
    let mut sc = Scene::new();
    let mut t = 3.0;
    for _ in 0..60 { sc.step(t); t += 1.0 / 60.0; }
    let n = 300;
    for (name, still, lines, halo) in [("swaying, lines, halo", false, 0.5, true), ("still, lines, halo", true, 0.5, true), ("still, no lines, halo", true, 0.0, true), ("still, no lines, no halo", true, 0.0, false), ("swaying, no lines, halo", false, 0.0, true)] {
        sc.cubes[1].lines = lines;
        sc.cubes[1].halo = halo;
        let t0 = Instant::now();
        for _ in 0..n {
            sc.step(t);
            let tt = t;
            let c = &mut sc.cubes[1];
            run(&ctx, &mut r, &mut buf, w, h, t, &mut |ui| { egui::CentralPanel::default().show_inside(ui, |ui| { c.ui_at(ui, ACCENT, still, tt); }); });
            t += 1.0 / 60.0;
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
        eprintln!("streaming at 60 words a second, {} ({}x{}): {:.2} ms a frame, about {:.0}% of one core at 60 frames a second", name, w, h, ms, ms * 6.0);
    }
    // As quick view really shows it: a 520 x 760 window, the cube in its 280-high strip at the top, the chat below;
    // words at 60 a second, frames at the cube's own cap (30 a second, each showing both words since the last).
    for (name, still) in [("quick view, swaying", false), ("quick view, still", true)] {
        sc.cubes[1].lines = 0.5;
        sc.cubes[1].halo = true;
        let secs = 5.0;
        let t0 = Instant::now();
        let mut k = 0;
        let end = t + secs;
        while t < end {
            sc.step(t);
            if k % 2 == 0 {
                let tt = t;
                let c = &mut sc.cubes[1];
                run(&ctx, &mut r, &mut buf, w, h, t, &mut |ui| {
                    egui::Panel::top("cube").exact_size(280.0).show_inside(ui, |ui| { c.ui_at(ui, ACCENT, still, tt); });
                    egui::CentralPanel::default().show_inside(ui, |ui| { for i in 0..12 { ui.label(format!("A line of the chat, number {}, that stays where it is while the cube lights up.", i)); } });
                });
            }
            k += 1;
            t += 1.0 / 60.0;
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!("{}: {:.1}% of one core (60 words a second, 30 frames a second)", name, ms / (secs * 1000.0) * 100.0);
    }
    // What a slow turn would cost (not built): turning changes the view, so every frame the whole cube is drawn again
    // instead of copied. Stood in for by a strip 1 point taller or shorter each frame, which forces the same full
    // redraw (resting cube, lit blocks, window picture). At rest and while words stream, in quick view's layout.
    for (name, k) in [("at rest", 0usize), ("words streaming", 1usize)] {
        let t0 = Instant::now();
        for i in 0..n {
            if k == 1 { sc.step(t); }
            let tt = t;
            let c = &mut sc.cubes[k];
            let strip = if i % 2 == 0 { 280.0 } else { 279.0 };
            run(&ctx, &mut r, &mut buf, w, h, t, &mut |ui| {
                egui::Panel::top("cube").exact_size(strip).show_inside(ui, |ui| { c.ui_at(ui, ACCENT, true, tt); });
                egui::CentralPanel::default().show_inside(ui, |ui| { for i in 0..12 { ui.label(format!("A line of the chat, number {}, that stays where it is while the cube lights up.", i)); } });
            });
            t += 1.0 / 60.0;
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
        eprintln!("a turning frame, {}: {:.2} ms, so {:.1}% of one core at 10 frames a second, {:.1}% at 30", name, ms, ms, ms * 3.0);
    }
    // and at rest: no frames are asked for at all; one redraw of the same picture costs
    let t0 = Instant::now();
    let c = &mut sc.cubes[0];
    for _ in 0..n { run(&ctx, &mut r, &mut buf, w, h, t, &mut |ui| { egui::CentralPanel::default().show_inside(ui, |ui| { c.ui_at(ui, ACCENT, false, 100.0); }); }); }
    eprintln!("a redraw at rest (only when egui is woken for something else): {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0 / n as f64);
}
