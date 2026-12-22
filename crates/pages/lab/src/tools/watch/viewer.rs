//! The activation monitor's viewer (Bob's public/watch.js, drawn flat instead of as a 3D block): a recording played
//! token by token over the expert map, the skill each expert leans to, three zoom levels (the whole model, one
//! layer, one expert), the weight and difference maps, trying a cut, dials, training targets, and before and after.
use super::draw::{self, Cell};
use super::math::{self as m, Dial, Recording, Spec};
use crate::kit::{self, Net};
use egui::RichText;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hide { Skill(usize), Never, Even }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom { Brain, Floor, Expert }

/// Another scan beside this one.
pub struct Compare {
    pub rec: Recording,
    pub sp: Spec,
    /// This scan's clip -> the other scan's clip.
    pub map: HashMap<usize, usize>,
    pub result: m::Cmp,
    pub cross: bool,
    pub names: [String; 2],
    pub lined: String,
}

pub const SPEEDS: [(f64, &str); 6] = [(0.5, "One token every two seconds"), (1.0, "One token a second"), (3.0, "Slow"), (8.0, "Normal"), (20.0, "Fast"), (50.0, "Very fast")];

pub struct Viewer {
    /// (model id, recording id) in this Lab.
    pub src: (String, String),
    pub base: Recording,
    pub rec: Recording,
    pub sp: Spec,
    /// The answer of `/api/lab/watch/read` beyond the recording itself (keep, parts, saw, cut, dials, from).
    pub extra: Value,
    /// "" (skills), "p<k>" (patterns), "w" (weight map) or "d" (difference map).
    pub by: String,
    pub vs: String,
    pub heat: Option<Vec<Vec<Option<f64>>>>,
    pub heat_says: String,
    pub floors_on: bool,
    fscale: Option<(Vec<f64>, Vec<f64>)>,
    pub hidden: HashSet<Hide>,
    pub only: String,
    pub frames: Vec<(usize, usize)>,
    pub t: f64,
    pub playing: bool,
    pub speed: f64,
    last: Option<Instant>,
    pub zoom: Zoom,
    pub floor: usize,
    pub expert: usize,
    pub cut_on: bool,
    /// "" by hand, "c<cover>" or "k<n>".
    pub cut_how: String,
    pub keep_n: usize,
    pub off: Option<Vec<HashSet<usize>>>,
    pub asked_unload: bool,
    pub dials: Vec<(String, Vec<Dial>)>,
    pub dial_what: String,
    pub dial_scale: f64,
    pub dial_skill: usize,
    pub asked_dial_unload: bool,
    pub train_from: String,
    pub train_name: String,
    pub train_says: String,
    pub cmp: Option<Compare>,
    pub cmp_with: String,
    pub cmp_others: Vec<(String, String)>,
    pub cmp_says: String,
    /// The models with scans of the same layer count, waiting to be listed for comparison.
    cmp_brains: Vec<(String, String)>,
    pub says: String,
    pub brains: Vec<(String, String)>,
}

impl Viewer {
    /// A viewer on a recording as `/api/lab/watch/read` answered it. `brains` = every model in the Lab (id, name).
    pub fn open(src: (String, String), j: &Value, brains: Vec<(String, String)>) -> Result<Viewer, String> {
        let base = m::clean_recording(j)?;
        let sp = m::specialise(&base);
        let fscale = m::floor_scale(&base);
        let frames = m::timeline(&base, None);
        let scan_dials = m::dials_from(&j["dials"]);
        let mut extra = json!({});
        for k in ["keep", "parts", "saw", "cut", "dials", "from"] { if let Some(x) = j.get(k) { extra[k] = x.clone(); } }
        let dials = if scan_dials.is_empty() { vec![] } else { vec![(format!("From this scan: {}", m::dial_words(&scan_dials)), scan_dials)] };
        let part = base.brain.kind != "neurons";
        Ok(Viewer {
            src, rec: base.clone(), base, sp, extra, by: String::new(), vs: String::new(), heat: None, heat_says: String::new(), floors_on: false, fscale,
            hidden: HashSet::new(), only: String::new(), frames, t: 0.0, playing: false, speed: 8.0, last: None, zoom: Zoom::Brain, floor: 0, expert: 0,
            cut_on: false, cut_how: String::new(), keep_n: 0, off: None, asked_unload: false, dials, dial_what: if part { "part".into() } else { "attn".into() }, dial_scale: 1.0, dial_skill: 0,
            asked_dial_unload: false, train_from: String::new(), train_name: String::new(), train_says: String::new(), cmp: None, cmp_with: String::new(), cmp_others: vec![], cmp_says: String::new(),
            cmp_brains: vec![], says: String::new(), brains,
        })
    }

    fn w(&self, s: &str) -> String { m::say(&self.rec, s) }
    fn part_word(&self) -> &'static str { if self.rec.brain.kind == "heads" { "head" } else { "expert" } }
    fn i(&self) -> usize { (self.t.floor() as usize).min(self.frames.len().saturating_sub(1)) }

    /// Lists the scans this one can be compared with: this model's other scans, then other models' with the same
    /// layer count (each read with `/api/lab/watch/view`).
    pub fn list_compare(&mut self, net: &mut Net, this_view: &Value, all: &Value) {
        let from = kit::s(&self.extra, "from").to_string();
        self.cmp_others = kit::arr(this_view, "recordings").iter().filter(|x| kit::s(x, "id") != self.src.1).map(|x| {
            let id = kit::s(x, "id").to_string();
            let name = if kit::s(x, "name").is_empty() { id.clone() } else { kit::s(x, "name").to_string() };
            let when = kit::s(x, "when");
            (id.clone(), format!("{}{}{}", name, if when.is_empty() { String::new() } else { format!(", {}", when) }, if id == from { " (the scan this one was made from)" } else { "" }))
        }).collect();
        self.cmp_brains = kit::arr(all, "brains").iter().filter(|b| kit::s(b, "id") != self.src.0 && kit::n(b, "layers") as usize == self.rec.brain.layers)
            .map(|b| (kit::s(b, "id").to_string(), kit::s(b, "name").to_string())).collect();
        for (id, _) in self.cmp_brains.clone() { net.post(&format!("v-cmpview:{}", id), "/api/lab/watch/view", json!({ "brain": id })); }
        if !from.is_empty() && self.cmp_others.iter().any(|x| x.0 == from) { self.compare_with(net, &from); }
    }

    /// Re-colours by skills or by the patterns found (k > 0).
    pub fn set_by(&mut self, net: &mut Net, by: &str) {
        self.by = by.to_string();
        if by == "w" || by == "d" {
            if !self.rec.patterns.is_empty() { self.relook(0); }
            self.heat = None;
            if by == "d" { self.heat_says = "Pick the model to compare with.".into(); if !self.vs.is_empty() { self.load_weights(net); } } else { self.vs.clear(); self.load_weights(net); }
            return;
        }
        self.heat = None; self.heat_says.clear();
        let k = by.strip_prefix('p').and_then(|x| x.parse().ok()).unwrap_or(0);
        self.relook(k);
    }

    fn relook(&mut self, k: usize) {
        self.rec = if k > 0 { m::find_patterns(&self.base, k) } else { self.base.clone() };
        self.sp = m::specialise(&self.rec);
        self.hidden.clear(); self.only.clear(); self.cut_on = false; self.keep_n = 0; self.cut_how.clear(); self.off = None; self.asked_unload = false;
        self.dial_skill = 0;
        let keep = self.frames.get(self.i()).copied();
        self.frames = m::timeline(&self.rec, None);
        self.t = keep.and_then(|k| self.frames.iter().position(|f| *f == k)).unwrap_or(0) as f64;
    }

    /// The weight map (`vs` empty) or the difference map against another model: `POST /api/lab/watch/weights`.
    pub fn load_weights(&mut self, net: &mut Net) {
        if self.by == "d" && self.vs.is_empty() { self.heat_says = "Pick the model to compare with.".into(); return; }
        self.heat_says = "Reading the weights from the model file...".into();
        net.post("v-weights", "/api/lab/watch/weights", json!({ "brain": self.src.0, "vs": self.vs, "kind": self.base.brain.kind, "experts": self.base.brain.experts, "layers": self.base.brain.layers }));
    }

    pub fn set_only(&mut self, only: &str) {
        self.only = only.to_string();
        let keep = self.frames.get(self.i()).copied();
        self.frames = m::timeline(&self.rec, if only.is_empty() { None } else { Some(only) });
        self.t = keep.and_then(|k| self.frames.iter().position(|f| *f == k)).unwrap_or(0) as f64;
    }

    pub fn seek(&mut self, i: i64) { self.t = i.clamp(0, self.frames.len() as i64 - 1).max(0) as f64; }
    pub fn play(&mut self, on: bool) { self.playing = on && self.frames.len() > 1; if self.playing && self.t >= (self.frames.len() - 1) as f64 { self.t = 0.0; } self.last = None; }
    pub fn step(&mut self, d: i64) { self.play(false); self.seek(self.i() as i64 + d); }
    pub fn jump_clip(&mut self, dir: i64) {
        let Some(&(cur, _)) = self.frames.get(self.i()) else { return };
        let mut i = self.i();
        if dir < 0 {
            while i > 0 && self.frames[i - 1].0 == cur { i -= 1; }
            if i == self.i() && i > 0 { let c = self.frames[i - 1].0; i -= 1; while i > 0 && self.frames[i - 1].0 == c { i -= 1; } }
        } else { while i < self.frames.len() - 1 && self.frames[i].0 == cur { i += 1; } }
        self.seek(i as i64);
    }

    /// Recomputes the cut being tried.
    pub fn recut(&mut self) {
        if !self.cut_on { self.off = None; return; }
        let skills: HashSet<usize> = self.hidden.iter().filter_map(|h| if let Hide::Skill(i) = h { Some(*i) } else { None }).collect();
        let cover = self.cut_how.strip_prefix('c').and_then(|x| x.parse().ok()).unwrap_or(0.0);
        self.off = Some(m::cut_of(&self.rec, &self.sp, &skills, self.hidden.contains(&Hide::Never), self.keep_n, cover));
    }

    /// Scan again with the experts turned off: `POST /api/lab/watch/start { brain, again, keep, unload }`.
    pub fn rescan_cut(&mut self, net: &mut Net) {
        let Some(off) = &self.off else { return };
        let keep = m::keep_list(&self.rec, off);
        net.post("v-rescan", "/api/lab/watch/start", json!({ "brain": self.src.0, "again": self.src.1, "keep": keep, "unload": self.asked_unload }));
    }

    pub fn dials_now(&self) -> Vec<Dial> {
        let all: Vec<Dial> = self.dials.iter().flat_map(|x| x.1.clone()).collect();
        m::clean_dials(&all, if self.rec.brain.kind == "neurons" { 0 } else { self.rec.brain.experts }, self.rec.brain.layers).unwrap_or_default()
    }

    /// Adds a dial for what is picked (this part, every part of a skill, a layer's attention or feed-forward block).
    pub fn set_dial(&mut self) {
        let scale = m::dial_scale(self.dial_scale); let x = format!("x{:.2}", scale); let part = self.part_word();
        let entry = match self.dial_what.as_str() {
            "part" => (format!("Layer {}, {} {}: {}", self.floor + 1, part, self.expert, x), vec![Dial { kind: part.into(), layer: self.floor, index: self.expert, scale }]),
            "skill" => {
                let si = self.dial_skill.min(self.rec.skills.len() - 1);
                let items = m::skill_dials(&self.sp, si, scale, part);
                if items.is_empty() { self.says = format!("No {} leans to {} in this scan, so there is nothing to turn.", part, self.rec.skills[si].label); return; }
                (format!("Every {} of {} ({}): {}", part, self.rec.skills[si].label, m::thousands(items.len() as i128), x), items)
            }
            w => (format!("Layer {}'s {}: {}", self.floor + 1, if w == "attn" { "attention" } else { "feed-forward block" }, x), vec![Dial { kind: w.into(), layer: self.floor, index: 0, scale }]),
        };
        let keys: HashSet<String> = entry.1.iter().map(Dial::key).collect();
        self.dials.retain(|e| !(e.1.len() == entry.1.len() && e.1.iter().all(|d| keys.contains(&d.key()))));
        self.dials.push(entry); self.asked_dial_unload = false; self.says.clear();
    }

    /// Scan again with these dials: `POST /api/lab/watch/start { brain, again, dials, what, unload }`.
    pub fn rescan_dials(&mut self, net: &mut Net) {
        let d = self.dials_now(); if d.is_empty() { return; }
        net.post("v-dialscan", "/api/lab/watch/start", json!({ "brain": self.src.0, "again": self.src.1, "dials": d.iter().map(Dial::to_json).collect::<Vec<_>>(), "what": if self.rec.brain.kind == "heads" { "heads" } else { "" }, "unload": self.asked_dial_unload }));
    }

    /// The part lists a training run may change: (id, why, skill id, label, items).
    pub fn train_choices(&self) -> Vec<(String, String, String, String, Vec<Dial>)> {
        let mut out = vec![]; let part = self.part_word();
        if self.rec.brain.kind != "neurons" {
            for (i, s) in self.rec.skills.iter().enumerate() {
                let items = m::skill_dials(&self.sp, i, 0.0, part);
                if !items.is_empty() { out.push((format!("skill:{}", i), "skill".into(), s.id.clone(), format!("Every {} of {} ({})", part, s.label, m::thousands(items.len() as i128)), items)); }
            }
        }
        let dl = self.dials_now();
        if !dl.is_empty() { out.push(("dials".into(), "dials".into(), String::new(), format!("The dials set now ({})", m::thousands(dl.len() as i128)), dl)); }
        if let Some(c) = &self.cmp { if !c.cross && self.rec.brain.kind == "experts" { let mv = m::moved_blocks(&c.rec, &self.base, 64); if !mv.is_empty() { out.push(("moved".into(), "moved".into(), String::new(), format!("The {} experts that moved most in Before and after", mv.len()), mv)); } } }
        out
    }

    /// Saves the picked list as training targets: `POST /api/lab/watch/targets`.
    pub fn save_targets(&mut self, net: &mut Net) {
        let ch = self.train_choices();
        let Some(c) = ch.iter().find(|c| c.0 == self.train_from).or(ch.first()) else { return };
        let label = if self.train_name.trim().is_empty() { format!("{}: {}", self.rec.brain.name, c.3) } else { self.train_name.trim().to_string() };
        let mut body = json!({ "brain": self.src.0, "from": self.src.1, "why": c.1, "label": label, "kind": self.rec.brain.kind, "targets": c.4.iter().map(Dial::target).collect::<Vec<_>>() });
        if !c.2.is_empty() { body["skill"] = json!(c.2); }
        net.post("v-targets", "/api/lab/watch/targets", body);
    }

    /// Reads another scan to compare with: an id of this model's, or "model|id".
    pub fn compare_with(&mut self, net: &mut Net, id: &str) {
        self.cmp_with = id.to_string();
        if id.is_empty() { self.cmp = None; self.cmp_says.clear(); return; }
        let (brain, rid) = id.split_once('|').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((self.src.0.clone(), id.to_string()));
        net.post("v-cmpread", "/api/lab/watch/read", json!({ "brain": brain, "id": rid }));
    }

    fn compare_rec(&mut self, j: &Value, cross: bool) {
        let go = || -> Result<Compare, String> {
            let other = m::clean_recording(j)?;
            let cross = cross || other.brain.name != self.base.brain.name;
            let (a, b, lined) = m::pair_up(&other, &self.base, j.get("keep").filter(|k| k.is_object()), self.extra.get("keep").filter(|k| k.is_object()))?;
            let result = m::compare_scans(&a, &b);
            let names = if cross { [if other.brain.name.is_empty() { "The other model".to_string() } else { other.brain.name.clone() }, if self.base.brain.name.is_empty() { "This model".to_string() } else { self.base.brain.name.clone() }] } else { ["Before".to_string(), "After".to_string()] };
            let lined = match lined { "a" => format!(" {} is lined up with the larger model by its keep file.", other.brain.name), "b" => format!(" {} is lined up with the larger model by its keep file.", self.base.brain.name), _ => String::new() };
            Ok(Compare { sp: m::specialise(&other), map: result.clips.iter().map(|x| (x.after, x.before)).collect(), rec: other, result, cross, names, lined })
        };
        match go() {
            Ok(c) => { self.cmp_says = format!("{}{}", Self::cmp_words(&c), c.lined); self.cmp = Some(c); }
            Err(e) => { self.cmp = None; self.cmp_says = format!("Could not compare with that scan: {}.", e); }
        }
    }

    fn cmp_words(c: &Compare) -> String { if c.cross { m::pair_words(&c.result, &c.names[0], &c.names[1]) } else { m::compare_words(&c.result) } }

    pub fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        if let Some(b) = tag.strip_prefix("v-cmpview:") {
            if let Ok(v) = r {
                let name = self.cmp_brains.iter().find(|x| x.0 == b).map(|x| x.1.clone()).unwrap_or_default();
                for x in kit::arr(&v, "recordings") {
                    let id = kit::s(x, "id"); let when = kit::s(x, "when");
                    self.cmp_others.push((format!("{}|{}", b, id), format!("{}: {}{}", name, if kit::s(x, "name").is_empty() { id } else { kit::s(x, "name") }, if when.is_empty() { String::new() } else { format!(", {}", when) })));
                }
            }
            return;
        }
        match tag {
            "v-weights" => match r {
                Ok(v) => {
                    if self.by != "w" && self.by != "d" { return; }
                    self.heat = Some(kit::arr(&v, "vals").iter().map(|fl| fl.as_array().map(|a| a.iter().map(Value::as_f64).collect()).unwrap_or_default()).collect());
                    let by: Vec<f64> = kit::arr(&v, "raw").iter().map(|fl| { let x: Vec<f64> = fl.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default(); if x.is_empty() { 0.0 } else { x.iter().sum::<f64>() / x.len() as f64 } }).collect();
                    let most = by.iter().enumerate().fold((0, f64::MIN), |a, (i, &x)| if x > a.1 { (i, x) } else { a });
                    self.heat_says = if kit::s(&v, "kind") == "change" {
                        self.w(&format!("Coloured by how much each expert's weights differ from {}. Layer {} changed the most, {}% on average. Some difference is only rounding when both are quantized, so compare the colours with each other more than with zero.", kit::s(&v, "vs"), most.0 + 1, (most.1 * 100.0).round()))
                    } else { self.w("Coloured by how strong each expert's weights are, against the others on its layer. The outline still shows what the model used, so a lit cell on a dark one is a weak expert doing the work.") };
                }
                Err(e) => { self.heat_says.clear(); self.says = e; }
            },
            "v-rescan" | "v-dialscan" => {
                let dial = tag == "v-dialscan";
                match r {
                    Ok(v) if kit::b(&v, "needUnload") => {
                        if dial { self.asked_dial_unload = true } else { self.asked_unload = true }
                        let n = kit::strs(&v, "names").join(", ");
                        self.says = format!("{} is on the graphics card, and the scan needs it. Press Unload and scan again to start; it loads again with your next chat.", if n.is_empty() { "The chat model".to_string() } else { n });
                    }
                    Ok(_) => {
                        if dial { self.asked_dial_unload = false } else { self.asked_unload = false }
                        self.says = if dial { "The new scan has started with these dials set. It appears in the list of scans when it is done; open it and Before and after compares the two.".into() }
                            else { "The new scan has started with those experts switched off. It appears in the list of scans when it is done.".into() };
                        net.reload_lab = true;
                    }
                    Err(e) => self.says = format!("Could not start that scan: {}", e),
                }
            }
            "v-targets" => match r {
                Ok(v) => { self.train_says = format!("Saved \"{}\" ({} parts). Pick it in judge training under Sparse fine-tuning (chosen experts only).", kit::s(&v, "label"), kit::num_text(&v["count"])); self.train_name.clear(); }
                Err(e) => self.train_says = format!("Could not save that list: {}", e),
            },
            "v-cmpread" => match r {
                Ok(v) => { let cross = self.cmp_with.contains('|'); self.compare_rec(&v, cross); }
                Err(e) => { self.cmp = None; self.cmp_says = format!("Could not compare with that scan: {}.", e); }
            },
            _ => {}
        }
    }

    // ---- drawing ----

    fn lit_at(&self, i: usize) -> Vec<(Vec<Vec<usize>>, usize)> {
        let mut out = vec![];
        let Some(&(cur, _)) = self.frames.get(i) else { return out };
        for k in (0..=5usize).rev() {
            if k > i { continue; }
            let (c, w) = self.frames[i - k]; if c != cur { continue; }
            out.push((self.rec.clips[c].e[w].clone(), k));
        }
        out
    }

    fn lit_b(&self, i: usize) -> Vec<(Vec<Vec<usize>>, usize)> {
        let mut out = vec![];
        let (Some(cmp), Some(&(cur, _))) = (&self.cmp, self.frames.get(i)) else { return out };
        let Some(&bi) = cmp.map.get(&cur) else { return out };
        let (c, a) = (&cmp.rec.clips[bi], &self.rec.clips[cur]);
        if c.e.is_empty() { return out; }
        let at = |w: usize| if w < a.prompt { w.min(c.e.len() - 1) } else { (c.prompt + (w - a.prompt)).min(c.e.len() - 1) };
        for k in (0..=5usize).rev() {
            if k > i { continue; }
            let (cl, w) = self.frames[i - k]; if cl != cur { continue; }
            out.push((c.e[at(w)].clone(), k));
        }
        out
    }

    /// The whole-model map for a recording; returns the cell pressed.
    fn brain_map(&self, ui: &mut egui::Ui, rec: &Recording, sp: &Spec, lit: &[(Vec<Vec<usize>>, usize)], main: bool) -> Option<(usize, usize)> {
        let t = widgets::theme(ui);
        let mut lit_now: Vec<HashSet<usize>> = vec![HashSet::new(); rec.brain.layers];
        let mut lit_old: Vec<HashSet<usize>> = vec![HashSet::new(); rec.brain.layers];
        for (row, age) in lit { for (l, ids) in row.iter().enumerate() { if l < lit_now.len() { for &e in ids { if *age == 0 { lit_now[l].insert(e); } else { lit_old[l].insert(e); } } } } }
        let heat = if main { self.heat.as_ref() } else { None };
        let off = if main { self.off.as_ref() } else { None };
        let picked = if main && self.zoom == Zoom::Expert { Some((self.floor, self.expert)) } else { None };
        draw::map(ui, rec.brain.layers, rec.brain.experts, 520.0, |l, e| {
            let mut c = Cell::default();
            let top = sp.top[l][e];
            let is_off = off.is_some_and(|o| o[l].contains(&e));
            if let Some(h) = heat {
                match h.get(l).and_then(|r| r.get(e)).copied().flatten() { Some(v) => c.fill = Some(draw::heat(&t, v as f32)), None => c.outline = Some(t.border) }
            } else if top < 0 {
                if !self.hidden.contains(&Hide::Never) { c.outline = Some(t.border); }
            } else if !self.hidden.contains(&Hide::Skill(top as usize)) && !(sp.even[l][e] && self.hidden.contains(&Hide::Even)) {
                let k = 0.2 + 0.8 * (sp.strength[l][e] * 1.6).min(1.0);
                c.fill = Some(draw::lerp(t.surface, draw::skill_colour(&t, top as usize), k as f32));
                if sp.even[l][e] { c.outline = Some(t.muted); }
            }
            if is_off { c.fill = Some(t.surface2); c.outline = None; }
            if lit_old[l].contains(&e) { c.outline = Some(t.muted); }
            if lit_now[l].contains(&e) { if is_off { c.cross = Some(t.danger); } else { c.outline = Some(t.text); } }
            if picked == Some((l, e)) { c.outline = Some(t.accent); }
            c
        })
    }

    fn legend(&mut self, ui: &mut egui::Ui) {
        let t = widgets::theme(ui);
        ui.label(widgets::strong("Show these", SMALL));
        let mut changed = false;
        for (i, s) in self.rec.skills.clone().iter().enumerate() {
            let n = self.sp.top.iter().flatten().filter(|&&x| x == i as i32).count();
            ui.horizontal(|ui| {
                let mut on = !self.hidden.contains(&Hide::Skill(i));
                draw::swatch(ui, draw::skill_colour(&t, i));
                if ui.checkbox(&mut on, format!("{} {}", m::letter(i), s.label)).changed() { if on { self.hidden.remove(&Hide::Skill(i)); } else { self.hidden.insert(Hide::Skill(i)); } changed = true; }
                kit::muted(ui, &format!("{} ({} lean clearly)", m::thousands(n as i128), m::thousands(self.sp.per[i].0 as i128)));
            });
        }
        if self.sp.evens > 0 {
            let mut on = !self.hidden.contains(&Hide::Even);
            ui.horizontal(|ui| { if ui.checkbox(&mut on, "All-rounders (outlined)").changed() { if on { self.hidden.remove(&Hide::Even); } else { self.hidden.insert(Hide::Even); } changed = true; } kit::muted(ui, &m::thousands(self.sp.evens as i128)); });
        }
        let mut on = !self.hidden.contains(&Hide::Never);
        let never = self.sp.total - self.sp.used;
        let label = self.w("Never picked");
        ui.horizontal(|ui| { if ui.checkbox(&mut on, label).changed() { if on { self.hidden.remove(&Hide::Never); } else { self.hidden.insert(Hide::Never); } changed = true; } kit::muted(ui, &m::thousands(never as i128)); });
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Ghost, "Show all", false) { self.hidden.clear(); changed = true; }
            if kit::act(ui, Kind::Ghost, "Hide every skill", false) { let keep: Vec<Hide> = self.hidden.iter().copied().filter(|h| !matches!(h, Hide::Skill(_))).collect(); self.hidden = (0..self.rec.skills.len()).map(Hide::Skill).chain(keep).collect(); changed = true; }
        });
        if changed { self.recut(); }
    }

    fn caption(&self, ui: &mut egui::Ui) {
        let i = self.i();
        let Some(&(ci, w)) = self.frames.get(i) else { return };
        let c = &self.rec.clips[ci];
        let si = c.by.as_ref().and_then(|b| b.get(w).copied()).or_else(|| self.rec.skills.iter().position(|s| s.id == c.skill)).unwrap_or(0);
        let clean = |s: &str| strip_markers(s);
        let (part, from) = m::part_of(c, w);
        let before: String = c.words[from.min(w)..w].iter().map(|x| clean(x)).collect();
        let now = clean(&c.words[w]);
        let end = if w + 1 == c.e.len() && w >= c.prompt { c.last.clone() } else { String::new() };
        ui.label(RichText::new(format!("{} {}: {}", m::letter(si), self.rec.skills.get(si).map(|s| s.label.as_str()).unwrap_or(""), c.question)).strong());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(RichText::new(format!("{}: ", m::part_label(part))).italics());
            ui.label(before.split_whitespace().collect::<Vec<_>>().join(" ") + " ");
            ui.label(RichText::new(if now.trim().is_empty() { "-".to_string() } else { now.clone() }).strong().underline());
            ui.label(end);
        });
        let picks: usize = c.e[w].iter().map(|l| l.len()).sum();
        let mut st = format!("Token {} of {}. Question {} of {}. {} experts picked for this token.", i + 1, self.frames.len(), ci + 1, self.rec.clips.len(), picks);
        if self.floors_on { if let Some(sc) = &self.fscale { if let Some(a) = m::floors_at(&self.base, sc, ci, w) { let mut v: Vec<(f64, usize)> = a.iter().enumerate().map(|(l, x)| (*x, l)).collect(); v.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap_or(std::cmp::Ordering::Equal)); st.push_str(&format!(" Busiest layers: {}.", v.iter().take(3).map(|x| (x.1 + 1).to_string()).collect::<Vec<_>>().join(", "))); } } }
        if let Some(off) = &self.off { let n: usize = c.e[w].iter().enumerate().map(|(l, ids)| ids.iter().filter(|x| off[l].contains(x)).count()).sum(); st.push_str(&format!(" {} of them are switched off (crossed out).", n)); }
        kit::muted(ui, &self.w(&st));
    }

    fn player(&mut self, ui: &mut egui::Ui) {
        if self.playing {
            let now = Instant::now();
            let dt = self.last.map(|l| now.duration_since(l).as_secs_f64().min(0.1)).unwrap_or(0.0);
            self.last = Some(now);
            self.t += dt * self.speed;
            if self.t >= (self.frames.len().max(1) - 1) as f64 { self.t = (self.frames.len().max(1) - 1) as f64; self.playing = false; }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
        ui.horizontal_wrapped(|ui| {
            if kit::act(ui, Kind::Primary, if self.playing { "Pause" } else { "Play" }, self.frames.len() < 2) { let p = !self.playing; self.play(p); }
            if kit::act(ui, Kind::Secondary, "Previous question", false) { self.jump_clip(-1); }
            if kit::act(ui, Kind::Secondary, "Back a token", false) { self.step(-1); }
            if kit::act(ui, Kind::Secondary, "Next token", false) { self.step(1); }
            if kit::act(ui, Kind::Secondary, "Next question", false) { self.jump_clip(1); }
            let sp: Vec<(String, String)> = SPEEDS.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
            let mut s = self.speed.to_string();
            if kit::pick(ui, "watch-speed", &mut s, &sp, "Normal") { self.speed = s.parse().unwrap_or(8.0); }
            let mut only = self.only.clone();
            let mut items = vec![(String::new(), "Every skill".to_string())];
            items.extend(self.base.skills.iter().map(|s| (s.id.clone(), s.label.clone())));
            ui.add_enabled_ui(self.rec.patterns.is_empty(), |ui| { if kit::pick(ui, "watch-only", &mut only, &items, "Every skill") { self.set_only(&only); } });
        });
        let mut i = self.i() as i64;
        let max = self.frames.len() as i64 - 1;
        if ui.add(egui::Slider::new(&mut i, 0..=max.max(0)).show_value(false)).changed() { self.play(false); self.seek(i); }
    }

    fn floor_view(&mut self, ui: &mut egui::Ui) {
        let t = widgets::theme(ui);
        let l = self.floor; let e_n = self.rec.brain.experts; let side = m::side_of(e_n).max(1);
        ui.label(widgets::strong(&format!("Layer {} of {} (index {})", l + 1, self.rec.brain.layers, l), SUBTITLE));
        kit::muted(ui, &self.w("Every square is one expert, with its number and its skill's letter. An outline marks the experts picked for the current token. Press a square to inspect that expert."));
        let lit: HashSet<usize> = self.frames.get(self.i()).map(|&(c, w)| self.rec.clips[c].e[w].get(l).cloned().unwrap_or_default().into_iter().collect()).unwrap_or_default();
        let dials: HashMap<usize, f64> = self.dials_now().into_iter().filter(|d| d.kind == self.part_word() && d.layer == l).map(|d| (d.index, d.scale)).collect();
        let size = ((ui.available_width() / side as f32).floor() - 2.0).clamp(14.0, 44.0);
        let mut pick = None;
        egui::Grid::new("watch-floor").spacing(egui::vec2(2.0, 2.0)).show(ui, |ui| {
            for e in 0..e_n {
                let top = self.sp.top[l][e];
                let cut = self.off.as_ref().is_some_and(|o| o[l].contains(&e));
                let dim = cut || if top >= 0 { self.hidden.contains(&Hide::Skill(top as usize)) } else { self.hidden.contains(&Hide::Never) };
                let (r, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
                let p = ui.painter();
                let fill = if top >= 0 && !dim { draw::lerp(t.surface, draw::skill_colour(&t, top as usize), (0.2 + 0.8 * (self.sp.strength[l][e] * 1.6).min(1.0)) as f32) } else { t.surface2 };
                p.rect_filled(r, 3.0, fill);
                let stroke = if lit.contains(&e) { egui::Stroke::new(2.0_f32, t.text) } else if self.sp.even[l][e] { egui::Stroke::new(1.0_f32, t.muted) } else { egui::Stroke::new(1.0_f32, t.border) };
                p.rect_stroke(r, 3.0, stroke, egui::StrokeKind::Inside);
                let mark = dials.get(&e).map(|s| if *s > 1.0 { "+" } else { "-" }).unwrap_or("");
                let label = if top >= 0 { format!("{}\n{}{}", e, m::letter(top as usize), mark) } else { format!("{}{}", e, mark) };
                let tc = if lightsmith_ui::tokens::contrast(t.text, fill) >= 4.5 { t.text } else { t.background };
                p.text(r.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(CAPTION.min(size / 2.4)), tc);
                if cut { p.line_segment([r.left_top(), r.right_bottom()], egui::Stroke::new(1.0_f32, t.danger)); }
                let tip = if top < 0 { format!("Expert {}: never picked", e) } else {
                    let st = (100.0 * self.sp.strength[l][e]).round() as i64;
                    format!("Expert {}: {}, {}, picked {} times", e, self.rec.skills[top as usize].label, if st as f64 >= m::LEANS * 100.0 { format!("leans to it ({} out of 100)", st) } else if self.sp.even[l][e] { "an all-rounder".to_string() } else { "too few picks to say more".to_string() }, self.sp.picks[l][e])
                };
                if resp.on_hover_text(self.w(&format!("{}{}", tip, if cut { ", switched off" } else { "" }))).clicked() { pick = Some(e); }
                if (e + 1) % side == 0 { ui.end_row(); }
            }
        });
        if let Some(e) = pick { self.expert = e; self.zoom = Zoom::Expert; }
    }

    fn expert_view(&self, ui: &mut egui::Ui) {
        let t = widgets::theme(ui);
        let d = m::expert_detail(&self.rec, &self.sp, self.floor, self.expert, 12);
        ui.label(widgets::strong(&self.w(&format!("Expert {} on layer {} (index {})", d.expert, d.layer + 1, d.layer)), SUBTITLE));
        if d.picks == 0 { ui.label(self.w("None of these questions picked this expert. A wider set of questions might.")); return; }
        let top = if d.top >= 0 { Some(&self.rec.skills[d.top as usize]) } else { None };
        let mut s = format!("Picked {} times in this recording.", m::thousands(d.picks as i128));
        if let Some(top) = top {
            s.push(' ');
            s.push_str(&if d.strength >= m::LEANS { format!("It leans to {} ({} out of 100, where 100 means only that skill used it).", top.label, (d.strength * 100.0).round()) }
                else if self.sp.even[d.layer][d.expert] { format!("An all-rounder: the skills share it about evenly, and it was picked often enough to say so. {} used it slightly more.", top.label) }
                else { format!("Picked too few times to assign it to one skill; {} used it slightly more.", top.label) });
        }
        ui.label(self.w(&s));
        for (si, pct) in &d.shares {
            ui.horizontal(|ui| {
                ui.add_sized(egui::vec2(180.0, 16.0), egui::Label::new(RichText::new(format!("{} {}", m::letter(*si), self.rec.skills[*si].label)).size(SMALL)).truncate());
                draw::bar(ui, 200.0, *pct as f32 / 100.0, draw::skill_colour(&t, *si));
                ui.label(RichText::new(format!("{}%", pct)).size(SMALL));
            });
        }
        let words: Vec<String> = d.words.iter().map(|(w, n)| { let c = strip_markers(w); format!("\"{}\" {}", if c.trim().is_empty() { if w.is_empty() { "(space)".to_string() } else { "(marker)".to_string() } } else { c }, n) }).collect();
        ui.label(format!("Tokens it was picked for most: {}.", if words.is_empty() { "none".into() } else { words.join(", ") }));
    }

    fn cut_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        ui.horizontal(|ui| {
            ui.label(widgets::strong("Try a cut", BODY));
            let mut on = self.cut_on;
            if widgets::switch(ui, &mut on).changed() { self.cut_on = on; self.asked_unload = false; self.recut(); }
        });
        if self.rec.brain.kind == "experts" && self.rec.skills.len() >= 2 {
            let mut items = vec![(String::new(), "By hand (what is hidden, or the busiest few)".to_string())];
            for c in m::COVERS { items.push((format!("c{}", c), format!("Coverage-based expert pruning ({}% of each skill's picks)", (c * 100.0).round()))); }
            for n in m::cut_steps(self.rec.brain.experts, self.rec.brain.used) { items.push((format!("k{}", n), format!("Keep the busiest {} of {} on each layer", n, self.rec.brain.experts))); }
            let mut how = self.cut_how.clone();
            ui.horizontal(|ui| {
                ui.label("Cut");
                if kit::pick(ui, "watch-cut-how", &mut how, &items, "By hand") {
                    self.cut_how = how.clone();
                    self.keep_n = how.strip_prefix('k').and_then(|x| x.parse().ok()).unwrap_or(0);
                    if !how.is_empty() { self.cut_on = true; }
                    self.asked_unload = false; self.recut();
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label("Keep only the busiest");
            let mut k = self.keep_n;
            if ui.add(egui::DragValue::new(&mut k).range(0..=self.rec.brain.experts)).changed() { self.keep_n = k; self.cut_how.clear(); if k > 0 { self.cut_on = true; } self.recut(); }
            ui.label("on each layer (0 keeps them all)");
        });
        match &self.off {
            None => {
                let co = self.extra["cut"]["off"].as_u64().unwrap_or(0);
                kit::muted(ui, &self.w(&if co > 0 { format!("This scan was made with {} experts switched off.", m::thousands(co as i128)) } else { "Hide skills or Never picked above, then switch this on: those experts go dark, and a crossed-out cell shows each time the model wanted one.".to_string() }));
            }
            Some(off) => {
                let fx = m::cut_effect(&self.rec, off);
                let cover = self.cut_how.strip_prefix('c').and_then(|x| x.parse::<f64>().ok());
                let mut s = String::new();
                if fx.off > 0 {
                    if let Some(c) = cover { s.push_str(&format!("The coverage cut ({}% of each skill's picks) keeps {} of {} experts on each layer. ", (c * 100.0).round(), self.rec.brain.experts - off[0].len(), self.rec.brain.experts)); }
                    s.push_str(&format!("{} of {} experts switched off. {}% of the picks in this scan went to them", m::thousands(fx.off as i128), m::thousands(fx.total as i128), fx.pct));
                    let worst = fx.per.iter().enumerate().max_by_key(|(i, p)| (p.2, std::cmp::Reverse(*i)));
                    if let (true, Some((i, p))) = (fx.lost > 0, worst) { s.push_str(&format!("; {} leaned on them most ({}%)", self.rec.skills[i].label, p.2)); }
                    s.push_str(". A real model would route to its next-best experts instead, so this shows how much it relied on them, not how much worse it would get.");
                } else { s.push_str("Nothing is switched off yet. Hide a skill or Never picked, or keep only the busiest few."); }
                kit::muted(ui, &self.w(&s));
                if fx.off > 0 && self.rec.brain.kind == "experts" && self.rec.patterns.is_empty() {
                    let busy = net.busy("v-rescan");
                    if kit::act(ui, Kind::Primary, if self.asked_unload { "Unload and scan again" } else { "Scan again with these switched off" }, busy) { self.rescan_cut(net); }
                }
            }
        }
    }

    fn dial_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        let part = self.part_word();
        let blocks = self.rec.brain.kind != "neurons";
        let mut items = vec![];
        if blocks {
            items.push(("part".to_string(), format!("This {} (layer {}, {} {})", part, self.floor + 1, part, self.expert)));
            items.push(("skill".to_string(), format!("Every {} of one {}", part, if self.rec.patterns.is_empty() { "skill" } else { "pattern" })));
        }
        items.push(("attn".into(), format!("Layer {}'s attention", self.floor + 1)));
        items.push(("ffn".into(), format!("Layer {}'s feed-forward block{}", self.floor + 1, if self.rec.brain.kind == "experts" { " (all its experts together)" } else { "" })));
        ui.horizontal_wrapped(|ui| {
            ui.label("Dial");
            kit::pick(ui, "watch-dial-what", &mut self.dial_what, &items, "Pick a part");
            if self.dial_what == "skill" {
                let skills: Vec<(String, String)> = self.rec.skills.iter().enumerate().map(|(i, s)| (i.to_string(), format!("{} {}", m::letter(i), s.label))).collect();
                let mut s = self.dial_skill.to_string();
                if kit::pick(ui, "watch-dial-skill", &mut s, &skills, "Skill") { self.dial_skill = s.parse().unwrap_or(0); }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Layer");
            let mut f = self.floor + 1;
            if ui.add(egui::DragValue::new(&mut f).range(1..=self.rec.brain.layers)).changed() { self.floor = f - 1; }
            if blocks {
                ui.label(if part == "head" { "Head" } else { "Expert" });
                ui.add(egui::DragValue::new(&mut self.expert).range(0..=self.rec.brain.experts - 1));
            }
            ui.label("Scale");
            ui.add(egui::Slider::new(&mut self.dial_scale, 0.0..=2.0).step_by(0.05).custom_formatter(|v, _| format!("x{:.2}", v)));
            if kit::act(ui, Kind::Secondary, "Set this dial", false) { self.set_dial(); }
        });
        let mut drop = None;
        for (i, (label, _)) in self.dials.iter().enumerate() {
            ui.horizontal(|ui| { ui.label(RichText::new(label).size(SMALL)); if kit::act(ui, Kind::Ghost, "Remove", false) { drop = Some(i); } });
        }
        if let Some(i) = drop { self.dials.remove(i); self.asked_dial_unload = false; }
        let list = self.dials_now();
        kit::muted(ui, &format!("{}{}", m::dial_words(&list), if list.is_empty() { " Press a cell in the map to choose it, or pick a layer." } else { " Parts turned up show a plus in the layer view, parts turned down a minus." }));
        ui.horizontal(|ui| {
            if !list.is_empty() && self.rec.patterns.is_empty() && kit::act(ui, Kind::Primary, if self.asked_dial_unload { "Unload and scan again" } else { "Scan again with these dials" }, net.busy("v-dialscan")) { self.rescan_dials(net); }
            if !self.dials.is_empty() && kit::act(ui, Kind::Ghost, "Remove every dial", false) { self.dials.clear(); self.asked_dial_unload = false; }
        });
    }

    fn train_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        if !self.rec.patterns.is_empty() { return; }
        let ch = self.train_choices();
        if ch.is_empty() { return; }
        kit::fold(ui, "watch-train", "Use these for training", |ui| {
            kit::muted(ui, "Saves a list of parts a training run may change; everything else stays frozen. Judge training reads it under Sparse fine-tuning (chosen experts only).");
            let items: Vec<(String, String)> = ch.iter().map(|c| (c.0.clone(), c.3.clone())).collect();
            if !ch.iter().any(|c| c.0 == self.train_from) { self.train_from = ch[0].0.clone(); }
            ui.horizontal_wrapped(|ui| {
                kit::pick(ui, "watch-train-from", &mut self.train_from, &items, "Pick a list");
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut self.train_name).char_limit(120).desired_width(200.0));
                if kit::act(ui, Kind::Secondary, "Save the list", net.busy("v-targets")) { self.save_targets(net); }
            });
            if !self.train_says.is_empty() { kit::muted(ui, &self.train_says); }
        });
    }

    fn compare_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        ui.label(widgets::strong("Before and after", BODY));
        if self.cmp_others.is_empty() { kit::muted(ui, "No other scan of this model, or of a model with the same layer count, to compare with."); }
        else {
            let mut items = vec![(String::new(), "(nothing, only this scan)".to_string())];
            items.extend(self.cmp_others.iter().cloned());
            let mut w = self.cmp_with.clone();
            if kit::pick(ui, "watch-cmp", &mut w, &items, "(nothing, only this scan)") { self.compare_with(net, &w); }
        }
        if !self.cmp_says.is_empty() { ui.label(RichText::new(&self.cmp_says).size(SMALL)); }
        if self.cmp.is_none() { return; }
        let i = self.i(); let lit = self.lit_b(i);
        let c = self.cmp.as_ref().unwrap();
        let cur = self.frames.get(i).map(|f| f.0);
        let one = cur.and_then(|cu| c.result.clips.iter().find(|x| x.after == cu));
        ui.columns(2, |cols| {
            cols[0].label(widgets::strong(&c.names[0], SMALL));
            self.brain_map(&mut cols[0], &c.rec, &c.sp, &lit, false);
            cols[1].label(widgets::strong(&c.names[1], SMALL));
            let mine = self.lit_at(i);
            self.brain_map(&mut cols[1], &self.rec, &self.sp, &mine, false);
        });
        match one {
            None => kit::muted(ui, "The other scan did not ask this question."),
            Some(one) => {
                let b = &c.rec.clips[one.before]; let a = &self.rec.clips[one.after];
                ui.label(format!("This question: {}% of the picks {} while reading it, and the answers {}.", (one.moved * 100.0).round(), if c.cross { "went to different experts" } else { "moved" },
                    if one.same_answer { if c.cross { "are the same" } else { "stayed the same" } } else if c.cross { "differ" } else { "changed" }));
                ui.columns(2, |cols| {
                    cols[0].label(widgets::strong(&c.names[0], SMALL)); cols[0].label(if b.answer.is_empty() { "(no answer)" } else { &b.answer });
                    cols[1].label(widgets::strong(&c.names[1], SMALL)); cols[1].label(if a.answer.is_empty() { "(no answer)" } else { &a.answer });
                });
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        let t = widgets::theme(ui);
        ui.label(widgets::strong(if self.rec.name.is_empty() { &self.rec.brain.name } else { &self.rec.name }, SUBTITLE));
        let b = &self.rec.brain;
        kit::muted(ui, &self.w(&format!("{}{}. {} layers of {} experts{}.", b.name, if self.rec.when.is_empty() { String::new() } else { format!(", recorded {}", self.rec.when) }, b.layers, b.experts, if b.used > 0 { format!(", {} picked for each token", b.used) } else { String::new() })));
        if !self.says.is_empty() { ui.label(RichText::new(&self.says).size(SMALL).color(t.warning)); }

        // colour by and zoom
        let mut by_items = vec![(String::new(), "The skills you asked about".to_string())];
        for k in m::PATTERN_CHOICES { by_items.push((format!("p{}", k), format!("Patterns found in the scan ({})", k))); }
        if self.base.brain.kind != "heads" {
            by_items.push(("w".into(), self.w("How strong each expert's weights are")));
            by_items.push(("d".into(), self.w("How much each expert differs from another model")));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Colour by");
            let mut by = self.by.clone();
            if kit::pick(ui, "watch-by", &mut by, &by_items, "The skills you asked about") { self.set_by(net, &by); }
            if self.by == "d" {
                let others: Vec<(String, String)> = self.brains.iter().filter(|b| b.0 != self.src.0).cloned().collect();
                let mut vs = self.vs.clone();
                if kit::pick(ui, "watch-vs", &mut vs, &others, "(pick a model)") { self.vs = vs; self.load_weights(net); }
            }
            if net.busy("v-weights") { badge(ui, Status::Busy, "Reading weights"); }
            ui.label("Zoom");
            let zi = [("brain".to_string(), "The whole model".to_string()), ("floor".into(), "One layer".into()), ("expert".into(), self.w("One expert"))];
            let mut z = match self.zoom { Zoom::Brain => "brain", Zoom::Floor => "floor", Zoom::Expert => "expert" }.to_string();
            if kit::pick(ui, "watch-zoom", &mut z, &zi, "The whole model") { self.zoom = match z.as_str() { "floor" => Zoom::Floor, "expert" => Zoom::Expert, _ => Zoom::Brain }; }
            if self.zoom != Zoom::Brain {
                ui.label("Layer"); let mut f = self.floor + 1; if ui.add(egui::DragValue::new(&mut f).range(1..=self.rec.brain.layers)).changed() { self.floor = f - 1; }
                if self.zoom == Zoom::Expert { ui.label(self.w("Expert")); ui.add(egui::DragValue::new(&mut self.expert).range(0..=self.rec.brain.experts - 1)); }
            }
            if self.fscale.is_some() {
                ui.label("Layer activity");
                let mut on = self.floors_on; if widgets::switch(ui, &mut on).changed() { self.floors_on = on; }
            }
        });
        if !self.heat_says.is_empty() { kit::muted(ui, &self.heat_says); }
        if !self.rec.patterns.is_empty() { kit::muted(ui, "The skills below are patterns found without labels: tokens that light the same experts, named by the tokens most their own."); }

        self.player(ui);
        self.caption(ui);

        ui.horizontal_top(|ui| {
            let w = ui.available_width();
            ui.vertical(|ui| {
                ui.set_width((w - 260.0).max(240.0));
                match self.zoom {
                    Zoom::Floor => self.floor_view(ui),
                    _ => {
                        let lit = self.lit_at(self.i());
                        let (rec, sp) = (self.rec.clone(), self.sp.clone());
                        if let Some((l, e)) = self.brain_map(ui, &rec, &sp, &lit, true) { self.floor = l; self.expert = e; self.zoom = Zoom::Expert; }
                        if self.floors_on { self.floor_strip(ui); }
                        if self.heat.is_some() { ui.horizontal(|ui| { kit::muted(ui, if self.by == "d" { "Same" } else { "Weaker for its layer" }); draw::bar(ui, 120.0, 1.0, t.accent); kit::muted(ui, if self.by == "d" { "Changed the most" } else { "Stronger for its layer" }); }); }
                        if self.zoom == Zoom::Expert { self.expert_view(ui); }
                    }
                }
            });
            ui.vertical(|ui| { ui.set_width(250.0_f32.min(w)); self.legend(ui); });
        });

        kit::fold(ui, "watch-words", "In words", |ui| {
            let mut lines = m::in_words(&self.rec, &self.sp);
            lines.push("The stronger an expert's colour, the more it is that skill's own. A faint one is shared by several skills.".into());
            if let Some(parts) = self.extra.get("parts").filter(|p| p.is_object()) {
                let k = &parts["kinds"];
                let all = kit::n(parts, "outside") + kit::arr(parts, "layers").iter().map(|p| kit::n(p, "experts") + kit::n(p, "other")).sum::<f64>();
                let all = if all > 0.0 { all } else { 1.0 };
                let pc = |n: f64| format!("{}%", ((1000.0 * n / all).round() / 10.0).max(0.1));
                let hd = self.rec.brain.kind == "heads";
                let mut s = format!("Parts that are not experts, by share of the weights: {}", if hd { format!("the feed-forward layers {}", pc(kit::n(k, "rest"))) } else { format!("attention {}", pc(kit::n(k, "attention"))) });
                if kit::n(k, "router") > 0.0 { s.push_str(&format!(", the router {}", pc(kit::n(k, "router")))); }
                s.push_str(&format!(", norms {}, embedding tables {}", pc(kit::n(k, "norms")), pc(kit::n(k, "tables"))));
                if kit::n(k, "rest") > 0.0 && !hd { s.push_str(&format!(", other {}", pc(kit::n(k, "rest")))); }
                s.push_str(". Every token passes through all of them, so none can be pruned.");
                lines.push(s);
            }
            lines.push("A few questions per skill show the pattern; they do not measure the model. A new scan with more questions gives a steadier picture.".into());
            for l in lines { ui.label(RichText::new(self.w(&l)).size(SMALL)); }
        });
        kit::fold(ui, "watch-cut", "Try a cut", |ui| self.cut_ui(ui, net));
        kit::fold(ui, "watch-dials", "Dials: turn a part up or down", |ui| self.dial_ui(ui, net));
        self.train_ui(ui, net);
        kit::fold(ui, "watch-cmp", "Before and after", |ui| self.compare_ui(ui, net));
    }

    fn floor_strip(&self, ui: &mut egui::Ui) {
        let (Some(sc), Some(&(c, w))) = (&self.fscale, self.frames.get(self.i())) else { return };
        let Some(a) = m::floors_at(&self.base, sc, c, w) else { return };
        let t = widgets::theme(ui);
        kit::muted(ui, "Layer activity for this token, each layer against its own usual range:");
        draw::map(ui, a.len(), 1, 12.0, |l, _| Cell { fill: Some(draw::heat(&t, a[l] as f32)), ..Default::default() });
    }
}

/// The chat template's own markers (`<|...|>`, `<think>`), left out of captions.
pub fn strip_markers(s: &str) -> String {
    let mut out = String::new(); let mut rest = s;
    loop {
        let a = rest.find("<|"); let b = rest.to_ascii_lowercase().find("<think>"); let c = rest.to_ascii_lowercase().find("</think>");
        let next = [a.map(|i| (i, 0)), b.map(|i| (i, 1)), c.map(|i| (i, 2))].into_iter().flatten().min_by_key(|x| x.0);
        let Some((i, k)) = next else { out.push_str(rest); break };
        out.push_str(&rest[..i]);
        rest = match k { 0 => match rest[i..].find("|>") { Some(j) => &rest[i + j + 2..], None => { out.push_str(&rest[i..]); "" } }, 1 => &rest[i + 7..], _ => &rest[i + 8..] };
        if rest.is_empty() { break; }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markers_are_stripped() {
        assert_eq!(strip_markers("<|im_start|>assistant"), "assistant");
        assert_eq!(strip_markers("a<think>b</think>c"), "abc");
        assert_eq!(strip_markers("plain"), "plain");
        assert_eq!(strip_markers("x<|open"), "x<|open");
    }
}
