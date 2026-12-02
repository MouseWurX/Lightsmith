// The brain cube in a real window, drawn the way quick view draws (egui_software_backend), fed made-up events, to
// measure what it costs: a brain loads, Bob writes at about 30 words a second for a while, then rests.
//
//   BOB_CUBE_DEMO_WORDS=30 cargo run --release --example cube_window
// Phases (seconds from start): 0-4 loading (10 reports a second), 4-6 resting, 6-16 writing, 16 on resting. It
// closes itself at 30 s. Each second it prints how many frames were drawn. BOB_CUBE_DEMO_STILL=1 (animation off),
// BOB_CUBE_DEMO_HALO=0, BOB_CUBE_DEMO_LINES=0..1, BOB_CUBE_DEMO_OFF=1 (only a line of text, for comparison).
use bob_quick::cube::Cube;
use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};
use serde_json::json;
use std::time::{Duration, Instant};

const ACCENT: egui::Color32 = egui::Color32::from_rgb(79, 163, 173);

struct Demo { cube: Cube, t0: Instant, words: f64, sent: usize, phase: u8, rnd: u64, frames: u64, sec: u64 }

impl Demo {
    fn next(&mut self) -> u64 { self.rnd = self.rnd.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); self.rnd >> 33 }
}

impl egui_software_backend::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _b: &mut SoftwareBackend) {
        let t = self.t0.elapsed().as_secs_f64();
        self.frames += 1;
        if t.floor() as u64 != self.sec { eprintln!("t={} frames={}", self.sec, self.frames); self.sec = t.floor() as u64; self.frames = 0; }
        let shape = json!([{ "label": "Riker", "experts": 128, "layers": 48, "kind": "experts", "used": 8 }]);
        if self.phase == 0 { self.cube.on_event(&json!({ "type": "cube-brains", "labels": [], "loading": "Riker", "shapes": shape })); self.phase = 1; }
        if self.phase == 1 { self.cube.on_event(&json!({ "type": "cube-load", "label": "Riker", "pct": (t * 25.0).min(100.0) })); if t >= 4.0 { self.cube.on_event(&json!({ "type": "cube-brains", "labels": ["Riker"], "loading": "", "shapes": shape })); self.phase = 2; } }
        if self.phase == 2 && t >= 6.0 { self.cube.on_event(&json!({ "type": "start" })); self.cube.on_event(&json!({ "type": "token" })); self.phase = 3; }
        if self.phase == 3 {
            let due = (((t - 6.0) * self.words) as usize).min(((16.0 - 6.0) * self.words) as usize);
            while self.sent < due {
                let e: Vec<Vec<u64>> = (0..48).map(|_| (0..8).map(|_| self.next() % 128).collect()).collect();
                self.cube.on_event(&json!({ "type": "trace-part", "label": "Riker", "experts": 128, "layers": 48, "used": 8, "kind": "experts", "from": self.sent, "prompt": 0, "words": [" w"], "e": [e] }));
                self.sent += 1;
            }
            if t >= 16.0 { self.cube.on_event(&json!({ "type": "done" })); self.phase = 4; }
        }
        if t >= 30.0 { std::process::exit(0); }
        let still = std::env::var("BOB_CUBE_DEMO_STILL").is_ok();
        self.cube.halo = std::env::var("BOB_CUBE_DEMO_HALO").map_or(true, |v| v != "0");
        self.cube.lines = std::env::var("BOB_CUBE_DEMO_LINES").ok().and_then(|v| v.parse().ok()).unwrap_or(0.5);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::from_rgb(10, 13, 15))).show_inside(ui, |ui| { if std::env::var("BOB_CUBE_DEMO_OFF").is_ok() { ui.label(format!("frame at {:.2}", t)); } else { self.cube.ui(ui, ACCENT, still); } });
    }
}

fn main() {
    let words: f64 = std::env::var("BOB_CUBE_DEMO_WORDS").ok().and_then(|v| v.parse().ok()).unwrap_or(30.0);
    let cfg = SoftwareBackendAppConfiguration::new().inner_size(Some(egui::vec2(520.0, 760.0))).title(Some("Brain cube".to_string()));
    let _ = egui_software_backend::run_app_with_software_backend(cfg, move |ctx| {
        // the made-up engine: wakes the window as the events would arrive (as bob-talk's listener does)
        let c = ctx.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            loop {
                let t = t0.elapsed().as_secs_f64();
                let step = if t < 4.2 { 0.1 } else if (6.0..16.1).contains(&t) { 1.0 / words } else { 0.5_f64.min(((if t < 6.0 { 6.0 } else { 30.0 }) - t).max(0.01)) };
                std::thread::sleep(Duration::from_secs_f64(step));
                if t < 4.2 || (6.0..16.1).contains(&t) || (5.9..6.1).contains(&t) || t >= 29.9 { c.request_repaint(); }
            }
        });
        let mut cube = Cube::new();
        cube.set_on(true);
        Demo { cube, t0: Instant::now(), words, sent: 0, phase: 0, rnd: 7, frames: 0, sec: 0 }
    });
}
