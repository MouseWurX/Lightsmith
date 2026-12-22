//! Journey: the old-console tile game that runs in Bob's page (public/journey-*.js); Bob's brain only keeps the save.
//!
//! This pass shows what Bob keeps: whether a journey is saved and what it holds (GET /api/adventure/journey, cleaned
//! by journey-rules.js cleanJourney), the trophy case (GET /api/adventure/journey/trophies), and a small picture of a
//! land rolled from a random seed (POST /api/adventure/journey/land, journey-world.js landSkeleton). Playing comes later.
use crate::spec::PageSpec;
use egui::{CornerRadius, Sense, Stroke, StrokeKind, Ui, Vec2};
use lightsmith_shell::{Ctx, Page, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind, Status};
use serde_json::{json, Value};

use super::adventure::kit::{alert, cap, choices, count, label_strong, list, muted, n, panel, plain, s, sub, text};

const JOURNEY: &str = "/api/adventure/journey";
const TROPHIES: &str = "/api/adventure/journey/trophies";
const LAND: &str = "/api/adventure/journey/land";
/// The land layout Bob makes today (journey-world.js LAYOUT); 1 is a save from 1.5.218 or before.
const LAYOUT: i64 = 2;

pub const SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large")];
const ALL_SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large"), ("vast", "Vast"), ("epic", "Epic"), ("campaign", "Campaign"), ("saga", "Saga")];
const STYLES: &[(&str, &str)] = &[("fantasy", "Fantasy"), ("scifi", "Science fiction"), ("cyber", "Cyberpunk"), ("steam", "Steampunk")];

fn name_in(table: &[(&str, &str)], id: &str) -> String { table.iter().find(|x| x.0 == id).map(|x| x.1.to_string()).unwrap_or_else(|| cap(id)) }

// ---------- The land picture (no egui) ----------

/// What a dot of the land picture is, drawn with the theme's neutral roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile { Water, Open, Rough, Blocked, Road, Place }

/// The tile letters of journey-world.js TILES, by kind.
pub fn tile_kind(c: char) -> Tile {
    match c {
        '~' | 'r' | '$' => Tile::Water,
        ':' | '=' => Tile::Road,
        '"' | 'F' | 'w' | 'd' | ',' | 'z' | 'y' => Tile::Rough,
        '^' | 'T' | '#' | 'Z' | 'W' | 'f' | 'h' | 'P' | 'Q' | '+' | '&' | 'B' | 'b' | 'k' | 'p' | 'q' | 'l' | 'n' | 'U' | '7' | 'R' | 'a' | 'Y' | 'i' | 'm' | 's' | 't' => Tile::Blocked,
        // Places: hamlet, village, town, castle, cave, dungeon, hut, Bob's Inn, and the peoples' homes and cities.
        'v' | 'V' | 'O' | 'K' | 'C' | 'D' | 'H' | 'I' | 'X' | 'L' | 'N' | 'E' | 'M' | 'J' | '1' | '2' | '3' | '4' | '5' | 'S' | 'A' => Tile::Place,
        _ => Tile::Open,
    }
}

/// One stretch of same-kind dots on a row of the picture: drawn as one rectangle, so a 240-dot picture costs a few
/// thousand rectangles rather than tens of thousands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run { pub y: usize, pub x: usize, pub len: usize, pub kind: Tile }

#[derive(Debug, Clone, PartialEq)]
pub struct Land {
    pub seed: String,
    pub size: String,
    /// Tiles across and down.
    pub w: i64,
    pub h: i64,
    /// Tiles per picture dot.
    pub k: i64,
    pub cols: usize,
    pub rows: usize,
    pub runs: Vec<Run>,
    pub sites: usize,
    /// Bob's Inn, in picture dots.
    pub home: Option<(usize, usize)>,
}

/// Reads POST /land's answer ({ land } or the land itself). None when it holds no picture.
pub fn parse_land(v: &Value) -> Option<Land> {
    let l = v.get("land").filter(|x| x.is_object()).unwrap_or(v);
    let pic = l.get("picture")?;
    let k = n(pic, "k", 1).max(1);
    let lines: Vec<&str> = list(pic, "rows").iter().filter_map(Value::as_str).collect();
    if lines.is_empty() {
        return None;
    }
    let mut runs = Vec::new();
    let mut cols = 0;
    for (y, line) in lines.iter().enumerate() {
        let mut x = 0;
        let mut cur: Option<Run> = None;
        for c in line.chars() {
            let kind = tile_kind(c);
            match cur.as_mut() {
                Some(r) if r.kind == kind => r.len += 1,
                _ => {
                    if let Some(r) = cur.take() { runs.push(r); }
                    cur = Some(Run { y, x, len: 1, kind });
                }
            }
            x += 1;
        }
        if let Some(r) = cur { runs.push(r); }
        cols = cols.max(x);
    }
    let home = l.get("home").filter(|h| h.get("x").is_some() && h.get("y").is_some())
        .map(|h| ((n(h, "x", 0).max(0) / k) as usize, (n(h, "y", 0).max(0) / k) as usize))
        .filter(|&(x, y)| x < cols && y < lines.len());
    Some(Land { seed: s(l, "seed").to_string(), size: s(l, "size").to_string(), w: n(l, "w", 0), h: n(l, "h", 0), k, cols, rows: lines.len(), runs, sites: list(l, "sites").len(), home })
}

/// A seed for a new land from any number (the view passes a random one): ten digits, as Bob's own seeds are numbers.
pub fn seed_from(x: u64) -> String { format!("{:010}", x % 10_000_000_000) }

pub fn land_body(seed: &str, size: &str) -> Value { json!({ "seed": seed, "size": size, "layout": LAYOUT }) }

// ---------- The save and the trophies (no egui) ----------

/// What a saved journey holds, as label and value lines, plus the party.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Summary { pub lines: Vec<(String, String)>, pub party: Vec<String>, pub seed: String, pub size: String, pub layout: i64 }

/// Reads a save as cleanJourney leaves it. None when there is no journey.
pub fn summary(j: &Value) -> Option<Summary> {
    if !j.is_object() || s(j, "seed").is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    let mut add = |k: &str, v: String| lines.push((k.to_string(), v));
    let or = |k: &str, d: &str| if s(j, k).is_empty() { d.to_string() } else { s(j, k).to_string() };
    add("Land", format!("{}, {}, seed {}", name_in(ALL_SIZES, &or("size", "medium")), name_in(STYLES, &or("style", "fantasy")).to_lowercase(), plain(s(j, "seed"))));
    let at = s(j, "at");
    let alt = match s(j, "alt") { "sky" => ", in the sky", "deep" => ", under the sea", _ => "" };
    add("Where", match at { "inn" | "" => "Bob's Inn".to_string(), "guest" => "The guest house behind Bob's Inn".to_string(), "world" => format!("Out on the land{alt}"), other => format!("{}{alt}", plain(other)) });
    let levels: Vec<i64> = list(j, "party").iter().map(|m| n(m, "level", 1)).collect();
    if let Some(top) = levels.iter().max() {
        add("Level", if levels.iter().all(|l| l == top) { format!("{top}") } else { format!("up to {top}") });
    }
    add("Coin", format!("{}", n(j, "coin", 0)));
    add("Walked", count(n(j, "steps", 0), "step", "steps"));
    add("Battles", format!("{}", n(j, "battles", 0)));
    add("Keepers beaten", format!("{}", list(j, "beaten").len()));
    let done = j.get("quests").and_then(Value::as_object).map(|q| q.values().filter(|v| v.as_str() == Some("done")).count()).unwrap_or(0);
    add("Quests done", format!("{done}"));
    if j.get("won").and_then(Value::as_bool) == Some(true) {
        add("Story", "Won".to_string());
    }
    let party = list(j, "party").iter().map(|m| {
        let classes: Vec<String> = list(m, "classes").iter().filter_map(Value::as_str).map(cap).collect();
        let cls = if classes.is_empty() { cap(s(m, "cls")) } else { classes.join(" and ") };
        let race = s(m, "race");
        let race = if race.is_empty() || race == "human" { String::new() } else { format!("{} ", cap(race)) };
        format!("{}, level {} {race}{cls}", plain(s(m, "name")), n(m, "level", 1))
    }).collect();
    Some(Summary { lines, party, seed: s(j, "seed").to_string(), size: s(j, "size").to_string(), layout: n(j, "layout", LAYOUT) })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trophy { pub name: String, pub what: String, pub detail: String }

/// The trophy case, newest first.
pub fn trophies(v: &Value) -> Vec<Trophy> {
    let mut out: Vec<Trophy> = list(v, "trophies").iter().filter(|t| !s(t, "name").is_empty()).map(|t| {
        let detail = [plain(s(t, "story")), s(t, "when").to_string()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
        Trophy { name: plain(s(t, "name")), what: plain(s(t, "what")), detail }
    }).collect();
    out.reverse();
    out
}

/// What the view knows. `None` while a call is out.
#[derive(Debug, Default)]
pub struct Jour {
    pub journey: Option<Result<Option<Summary>, String>>,
    pub trophies: Option<Result<Vec<Trophy>, String>>,
    pub land: Option<Land>,
    pub land_msg: String,
    pub land_pending: bool,
}

impl Jour {
    pub fn apply_reply(&mut self, tag: &str, result: Result<Value, String>) {
        match tag {
            JOURNEY => self.journey = Some(result.map(|v| summary(v.get("journey").unwrap_or(&Value::Null))).map_err(|e| plain(&e))),
            TROPHIES => self.trophies = Some(result.map(|v| trophies(&v)).map_err(|e| plain(&e))),
            LAND => {
                self.land_pending = false;
                match result.map(|v| parse_land(&v)) {
                    Ok(Some(l)) => { self.land = Some(l); self.land_msg.clear(); }
                    Ok(None) => self.land_msg = "Bob sent no picture of that land.".into(),
                    Err(e) => self.land_msg = plain(&e),
                }
            }
            _ => {}
        }
    }
}

// ---------- The view ----------

pub struct JourneyView {
    spec: PageSpec,
    st: Jour,
    size: String,
}

impl JourneyView {
    pub fn new(spec: PageSpec) -> Self { JourneyView { spec, st: Jour::default(), size: "medium".into() } }

    fn fetch(&mut self, cx: &mut Ctx) {
        let page = self.spec.id;
        self.st.journey = None;
        self.st.trophies = None;
        cx.spawn(page, JOURNEY, |b| b.get(JOURNEY));
        cx.spawn(page, TROPHIES, |b| b.get(TROPHIES));
    }

    fn roll(&mut self, cx: &mut Ctx, body: Value) {
        self.st.land_pending = true;
        self.st.land_msg.clear();
        cx.spawn(self.spec.id, LAND, move |b| b.post(LAND, &body));
    }
}

/// A fresh random number for a seed, from the standard library's per-process hash keys (no clock, no files).
fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u8(0);
    h.finish()
}

impl Page for JourneyView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }

    fn start(&mut self, cx: &mut Ctx) { self.fetch(cx); }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        if s(ev, "type") == "quick-connected" {
            self.fetch(cx);
        }
    }

    fn on_reply(&mut self, r: Reply, _cx: &mut Ctx) { self.st.apply_reply(&r.tag, r.result); }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        enum Do { Refresh, Roll(Value) }
        let mut todo = None;
        egui::ScrollArea::vertical().id_salt(("journey", self.spec.id)).auto_shrink([false, false]).show(ui, |ui| {
            widgets::heading(ui, self.spec.title);
            muted(ui, "Journey is a tile-map adventure: walk a land rolled from a seed, meet its people and fight in turn-based battles. Bob keeps the save.");
            ui.add_space(SPACE[1]);
            panel(ui, "", |ui| {
                ui.horizontal_wrapped(|ui| {
                    widgets::badge(ui, Status::Off, "Coming");
                    text(ui, "Playing Journey in Lightsmith is coming; play it in Bob for now.");
                });
            });

            panel(ui, "Your journey", |ui| {
                match &self.st.journey {
                    None => muted(ui, "Asking Bob for your journey."),
                    Some(Err(e)) => alert(ui, e),
                    Some(Ok(None)) => muted(ui, "You have no saved journey. Start one from Adventure in Bob."),
                    Some(Ok(Some(sm))) => {
                        for (k, v) in &sm.lines {
                            ui.horizontal_wrapped(|ui| {
                                label_strong(ui, k);
                                text(ui, v);
                            });
                        }
                        if !sm.party.is_empty() {
                            sub(ui, "Party");
                            for p in &sm.party {
                                text(ui, p);
                            }
                        }
                        ui.add_space(SPACE[1]);
                        if widgets::button(ui, Kind::Secondary, Some("globe"), "Show this journey's land").clicked() && !self.st.land_pending {
                            let mut b = land_body(&sm.seed, &sm.size);
                            b["layout"] = json!(sm.layout);
                            todo = Some(Do::Roll(b));
                        }
                    }
                }
            });

            panel(ui, "Trophy case", |ui| {
                match &self.st.trophies {
                    None => muted(ui, "Asking Bob for your trophies."),
                    Some(Err(e)) => alert(ui, e),
                    Some(Ok(list)) if list.is_empty() => muted(ui, "No trophies yet. Each keeper you beat on a journey puts one here, and they stay when a journey ends."),
                    Some(Ok(list)) => {
                        muted(ui, &count(list.len() as i64, "trophy", "trophies"));
                        for (i, t) in list.iter().enumerate() {
                            if i > 0 { widgets::divider(ui); }
                            label_strong(ui, &t.name);
                            if !t.what.is_empty() { text(ui, &t.what); }
                            if !t.detail.is_empty() { muted(ui, &t.detail); }
                        }
                    }
                }
            });

            panel(ui, "Roll a land", |ui| {
                muted(ui, "Bob makes a whole land from a seed: seas, rivers, mountains and forests, with towns joined by roads. The same seed always makes the same land.");
                ui.add_space(SPACE[1]);
                if let Some(id) = choices(ui, SIZES.iter().map(|(id, nm)| (*id, nm.to_string())), &self.size) {
                    self.size = id;
                }
                ui.add_space(SPACE[1]);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!self.st.land_pending, |ui| {
                        if widgets::button(ui, Kind::Primary, Some("dice"), "Roll a land").clicked() {
                            todo = Some(Do::Roll(land_body(&seed_from(random()), &self.size)));
                        }
                    });
                    if self.st.land_pending {
                        widgets::badge(ui, Status::Busy, "Rolling");
                    }
                });
                if !self.st.land_msg.is_empty() {
                    alert(ui, &self.st.land_msg);
                }
                if let Some(l) = &self.st.land {
                    ui.add_space(SPACE[2]);
                    muted(ui, &format!("Seed {}, {} by {} tiles, {}.", plain(&l.seed), l.w, l.h, count(l.sites as i64, "place", "places")));
                    ui.add_space(SPACE[1]);
                    draw_land(ui, l);
                    legend(ui);
                }
            });

            if widgets::button(ui, Kind::Ghost, None, "Refresh").clicked() {
                todo = Some(Do::Refresh);
            }
        });
        match todo {
            Some(Do::Refresh) => self.fetch(cx),
            Some(Do::Roll(b)) => self.roll(cx, b),
            None => {}
        }
    }
}

fn colour(t: &Theme, k: Tile) -> egui::Color32 {
    match k {
        Tile::Water => t.background,
        Tile::Open => t.surface2,
        Tile::Rough => t.border,
        Tile::Blocked => t.muted,
        Tile::Road => t.text,
        Tile::Place => t.accent,
    }
}

fn draw_land(ui: &mut Ui, l: &Land) {
    let t = widgets::theme(ui);
    let width = ui.available_width().min(560.0);
    let cell = (width / l.cols.max(1) as f32).clamp(1.0, 8.0);
    let size = Vec2::new(cell * l.cols as f32, cell * l.rows as f32);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::ZERO, t.background);
    for r in &l.runs {
        if r.kind == Tile::Water {
            continue;
        }
        let min = rect.min + Vec2::new(r.x as f32 * cell, r.y as f32 * cell);
        p.rect_filled(egui::Rect::from_min_size(min, Vec2::new(r.len as f32 * cell, cell)), CornerRadius::ZERO, colour(&t, r.kind));
    }
    if let Some((x, y)) = l.home {
        let c = egui::Rect::from_min_size(rect.min + Vec2::new(x as f32 * cell, y as f32 * cell), Vec2::splat(cell));
        p.rect_stroke(c.expand(3.0), CornerRadius::same(2), Stroke::new(2.0_f32, t.text), StrokeKind::Outside);
    }
    ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0_f32, t.border), StrokeKind::Outside);
}

fn legend(ui: &mut Ui) {
    let t = widgets::theme(ui);
    ui.add_space(SPACE[1]);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE[1];
        for (k, word) in [(Tile::Water, "Water"), (Tile::Open, "Open land"), (Tile::Rough, "Forest, swamp, desert"), (Tile::Blocked, "Mountains"), (Tile::Road, "Roads"), (Tile::Place, "Places")] {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            ui.painter().rect(r, CornerRadius::same(2), colour(&t, k), Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
            muted(ui, word);
            ui.add_space(SPACE[1]);
        }
    });
    muted(ui, "The ringed dot is Bob's Inn, where every journey starts.");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn land() -> Value {
        json!({ "land": {
            "seed": "0000000042", "size": "small", "layout": 2, "w": 8, "h": 6,
            "sites": [{ "id": "inn", "kind": "bobsinn", "x": 4, "y": 2 }, { "id": "t1", "kind": "town", "x": 6, "y": 4 }],
            "roads": [], "home": { "id": "inn", "x": 4, "y": 2, "exit": { "x": 4, "y": 3 } }, "piece": 32,
            "picture": { "k": 2, "rows": ["~~..", "~F:I", "^^TO"] }
        } })
    }

    #[test]
    fn a_land_becomes_runs_of_one_kind() {
        let l = parse_land(&land()).unwrap();
        assert_eq!((l.cols, l.rows, l.k, l.w, l.h, l.sites), (4, 3, 2, 8, 6, 2));
        assert_eq!(l.home, Some((2, 1)), "the inn in picture dots");
        assert_eq!(l.runs, vec![
            Run { y: 0, x: 0, len: 2, kind: Tile::Water }, Run { y: 0, x: 2, len: 2, kind: Tile::Open },
            Run { y: 1, x: 0, len: 1, kind: Tile::Water }, Run { y: 1, x: 1, len: 1, kind: Tile::Rough }, Run { y: 1, x: 2, len: 1, kind: Tile::Road }, Run { y: 1, x: 3, len: 1, kind: Tile::Place },
            Run { y: 2, x: 0, len: 3, kind: Tile::Blocked }, Run { y: 2, x: 3, len: 1, kind: Tile::Place },
        ]);
        // The land itself, without the { land } wrapper, reads the same.
        assert_eq!(parse_land(&land()["land"]), Some(l));
        assert_eq!(parse_land(&json!({ "land": { "picture": { "k": 1, "rows": [] } } })), None);
        assert_eq!(parse_land(&json!({ "error": "Which land?" })), None);
    }

    #[test]
    fn tiles_sort_into_kinds() {
        assert_eq!([tile_kind('~'), tile_kind('r'), tile_kind('.'), tile_kind('"'), tile_kind('^'), tile_kind('='), tile_kind('K'), tile_kind('?')],
            [Tile::Water, Tile::Water, Tile::Open, Tile::Rough, Tile::Blocked, Tile::Road, Tile::Place, Tile::Open]);
    }

    #[test]
    fn seeds_and_land_requests() {
        assert_eq!(seed_from(42), "0000000042");
        assert_eq!(seed_from(u64::MAX).len(), 10);
        assert_eq!(land_body("123", "large"), json!({ "seed": "123", "size": "large", "layout": 2 }));
    }

    #[test]
    fn a_saved_journey_reads_as_lines() {
        let j = json!({
            "v": 2, "seed": "1700000000000", "size": "vast", "style": "scifi", "layout": 1, "at": "world", "alt": "sky", "coin": 1250, "steps": 1, "battles": 7,
            "party": [{ "name": "Wren", "cls": "rogue", "classes": ["rogue", "wizard"], "race": "elf", "level": 4 }, { "name": "Bob", "cls": "fighter", "level": 3 }],
            "beaten": ["wyrm"], "quests": { "a": "done", "b": "given", "c": "done" }, "won": true
        });
        let sm = summary(&j).unwrap();
        let get = |k: &str| sm.lines.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone()).unwrap_or_default();
        assert_eq!(get("Land"), "Vast, science fiction, seed 1700000000000");
        assert_eq!(get("Where"), "Out on the land, in the sky");
        assert_eq!((get("Level"), get("Coin"), get("Walked"), get("Battles")), ("up to 4".into(), "1250".into(), "1 step".into(), "7".into()));
        assert_eq!((get("Keepers beaten"), get("Quests done"), get("Story")), ("1".into(), "2".into(), "Won".into()));
        assert_eq!(sm.party, vec!["Wren, level 4 Elf Rogue and Wizard".to_string(), "Bob, level 3 Fighter".to_string()]);
        assert_eq!((sm.seed.as_str(), sm.size.as_str(), sm.layout), ("1700000000000", "vast", 1));
        let inn = summary(&json!({ "seed": "1", "at": "inn", "party": [] })).unwrap();
        assert_eq!(inn.lines.iter().find(|(a, _)| a == "Where").unwrap().1, "Bob's Inn");
        assert_eq!(inn.lines.iter().find(|(a, _)| a == "Land").unwrap().1, "Medium, fantasy, seed 1", "a save without a size or style is a Medium fantasy land");
        assert_eq!(summary(&Value::Null), None);
        assert_eq!(summary(&json!({ "party": [] })), None, "no seed, no journey");
    }

    #[test]
    fn trophies_newest_first_and_replies() {
        let v = json!({ "trophies": [
            { "id": "a", "name": "Wyrm's tooth", "what": "Beat the wyrm.", "story": "The long road", "when": "2026-11-02" },
            { "id": "b", "name": "Crown \u{1F451}", "what": "", "story": "", "when": "" },
            { "id": "c", "name": "" }
        ] });
        let t = trophies(&v);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0], Trophy { name: "Crown".into(), what: String::new(), detail: String::new() });
        assert_eq!(t[1].detail, "The long road, 2026-11-02");

        let mut st = Jour::default();
        st.apply_reply(JOURNEY, Ok(json!({ "journey": null })));
        assert_eq!(st.journey, Some(Ok(None)));
        st.apply_reply(TROPHIES, Err("Can't reach Bob's brain. Is he still running?".into()));
        assert!(matches!(st.trophies, Some(Err(_))));
        st.land_pending = true;
        st.apply_reply(LAND, Ok(land()));
        assert!(!st.land_pending && st.land.is_some() && st.land_msg.is_empty());
        st.apply_reply(LAND, Err("Which land?".into()));
        assert_eq!(st.land_msg, "Which land?");
        assert!(st.land.is_some(), "the last land stays on screen");
        st.apply_reply(LAND, Ok(json!({})));
        assert_eq!(st.land_msg, "Bob sent no picture of that land.");
    }

    #[test]
    fn the_page_draws_without_a_window() {
        use crate::views::adventure::tests::{draw, spec};
        let mut p = JourneyView::new(spec("journey"));
        draw(&mut p);
        p.st.apply_reply(JOURNEY, Ok(json!({ "journey": { "seed": "5", "size": "small", "party": [{ "name": "Wren", "cls": "rogue", "level": 2 }] } })));
        p.st.apply_reply(TROPHIES, Ok(json!({ "trophies": [{ "id": "a", "name": "Tooth", "what": "Beat the wyrm." }] })));
        p.st.apply_reply(LAND, Ok(land()));
        draw(&mut p);
        p.st.apply_reply(JOURNEY, Err("Can't reach Bob's brain. Is he still running?".into()));
        p.st.apply_reply(TROPHIES, Ok(json!({ "trophies": [] })));
        draw(&mut p);
        assert!(!p.st.land_pending, "drawing alone sends nothing");
    }

    #[test]
    fn the_coming_soon_words_and_no_emoji() {
        let src = include_str!("journey.rs");
        assert!(src.contains("Playing Journey in Lightsmith is coming; play it in Bob for now."));
        assert!(src.chars().all(|c| (c as u32) < 0x2000));
    }
}
