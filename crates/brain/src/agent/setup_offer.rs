// "Set it up for you" for something to download (setup-offer.js NEEDS and planFor): what this computer would get
// for a job it can't do yet, from the model shop's list and the hardware (models::list, models::hardware), for the
// offer_setup card. Nothing downloads here; the card's answer (POST /api/setup/answer) stays Node's.

use crate::js::{self, get, truthy};
use crate::models;
use serde_json::{json, Map, Value};

/// One capability Bob can offer to set up: the slot it fills, which catalogue models can do it (by category, or one
/// model), an engine it always needs, and Bob's words for it.
pub struct Need {
    pub key: &'static str,
    pub slot: &'static str,
    pub cats: &'static [&'static str],
    pub edit: bool,
    pub model: &'static str,
    pub engine: &'static str,
    pub say: &'static str,
    pub what: &'static str,
}

/// setup-offer.js NEEDS, in its order.
pub const NEEDS: &[Need] = &[
    Need { key: "pictures", slot: "image", cats: &["images"], edit: false, model: "", engine: "", say: "make pictures", what: "a picture maker" },
    Need { key: "edits", slot: "edit", cats: &["images"], edit: true, model: "", engine: "", say: "change a picture and keep its look", what: "a picture editor" },
    Need { key: "video", slot: "video", cats: &["video"], edit: false, model: "", engine: "", say: "make video clips", what: "a video maker" },
    Need { key: "music", slot: "music", cats: &[], edit: false, model: "ace-step-music", engine: "audio", say: "make music", what: "the music maker" },
    Need { key: "sfx", slot: "sfx", cats: &[], edit: false, model: "", engine: "audio", say: "make sound effects", what: "the sound effects maker" },
    Need { key: "voice", slot: "speech", cats: &["speech"], edit: false, model: "", engine: "", say: "read replies aloud", what: "a voice" },
    Need { key: "hearing", slot: "voice", cats: &["voice"], edit: false, model: "", engine: "", say: "hear you talk", what: "ears (speech to text)" },
    Need { key: "ffmpeg", slot: "", cats: &[], edit: false, model: "", engine: "ffmpeg", say: "save things in other file types (MP3, JPG, WebM...)", what: "FFmpeg, the converter" },
    Need { key: "openscad", slot: "", cats: &[], edit: false, model: "", engine: "openscad", say: "make 3D parts", what: "OpenSCAD, the 3D part maker" },
    Need { key: "model3d", slot: "", cats: &[], edit: false, model: "", engine: "model3d", say: "turn pictures into 3D models", what: "the 3D workshop (TRELLIS.2, about 22 GB)" },
];

pub fn need(key: &str) -> Option<&'static Need> {
    NEEDS.iter().find(|n| n.key == key)
}

/// setup-offer.js gb.
fn gb(n: f64) -> String {
    if n >= 1.0 {
        if n >= 10.0 {
            format!("{} GB", js::num_text(js::round(n)))
        } else {
            format!("{:.1} GB", js::round(n * 10.0) / 10.0)
        }
    } else {
        format!("{} MB", js::num_text(js::round(n * 1000.0).max(1.0)))
    }
}

fn rank(m: &Value) -> f64 {
    match get(m, "pick").and_then(Value::as_str) {
        Some("best") => 0.0,
        Some("small") => 1.0,
        Some("tiny") => 2.0,
        _ => 3.0,
    }
}

fn num_or_nan(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(f64::NAN)
}

/// A JavaScript sort comparator's answer (NaN counts as equal) as an Ordering.
fn order(x: f64) -> std::cmp::Ordering {
    if x < 0.0 {
        std::cmp::Ordering::Less
    } else if x > 0.0 {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Equal
    }
}

/// equip.js enginesFor: the engines a set of models needs that aren't here yet.
fn engines_for(list: &[&Value], engines: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let available = |e: &Value| e.get("available") != Some(&json!(false));
    let mut add = |e: Option<&Value>| {
        if let Some(e) = e {
            let id = format!("engine:{}", js::string(get(e, "id")));
            if !truthy(get(e, "installed")) && available(e) && !out.contains(&id) {
                out.push(id);
            }
        }
    };
    for m in list {
        if truthy(get(m, "needs")) {
            add(engines.iter().find(|e| e.get("name") == m.get("needs")));
        }
        if js::concat_list(get(m, "files")).iter().any(|f| f["role"] == "gguf") {
            let be = engines.iter().find(|e| e["id"] == "brainengine");
            let lc = engines.iter().find(|e| e["id"] == "llamacpp");
            let be_ok = be.is_some_and(available);
            if !be.is_some_and(|e| truthy(get(e, "installed"))) && !(lc.is_some_and(|e| truthy(get(e, "installed"))) && !be_ok) {
                add(if be_ok { be } else { lc });
            }
        }
    }
    out
}

/// setup-offer.js planFor: { kind: 'download' | 'equip' | 'none', ... }. `list` is models::list, `hw` models::hardware.
pub fn plan_for(n: &Need, list: &Value, hw: &Value) -> Value {
    let empty = Vec::new();
    let models = list.get("models").and_then(Value::as_array).unwrap_or(&empty);
    let engines = list.get("engines").and_then(Value::as_array).unwrap_or(&empty);
    let integrated = truthy(js::at(hw, &["gpu", "integrated"]));
    let vram = if integrated {
        0.0
    } else {
        [get(hw, "vramGB"), js::at(hw, &["gpu", "vramGB"])].into_iter().find(|v| truthy(*v)).and_then(|v| v.and_then(Value::as_f64)).unwrap_or(0.0)
    };
    let able = |m: &Value| {
        let fits_job = if !n.model.is_empty() {
            m["id"] == n.model
        } else {
            n.cats.iter().any(|c| m["category"] == *c) && (n.cats.first() != Some(&"images") || truthy(js::at(m, &["use", "painter", "sdcpp", "edit"])) == n.edit)
        };
        fits_job && !truthy(get(m, "gated"))
    };
    let runs = |m: &Value| !truthy(get(m, "needs")) || engines.iter().find(|e| e.get("name") == m.get("needs")).is_none_or(|e| e.get("available") != Some(&json!(false)));
    let installed = |m: &Value| js::at(m, &["status", "state"]) == Some(&json!("installed"));
    let none = |why: String| json!({ "need": n.key, "kind": "none", "say": n.say, "what": n.what, "why": why });
    let equip = |m: &Value| {
        let mut eq = Map::new();
        eq.insert(js::string(get(m, "id")), json!([n.slot]));
        json!({ "need": n.key, "kind": "equip", "say": n.say, "what": n.what, "slot": n.slot, "model": { "id": m["id"], "name": m["name"] }, "ids": [], "sizeGB": 0, "equip": eq })
    };
    let here: Vec<&Value> = models.iter().filter(|m| able(m) && installed(m)).collect();
    let eng = if n.engine.is_empty() { None } else { engines.iter().find(|e| e["id"] == n.engine) };
    if let Some(first) = here.first() {
        if eng.is_none_or(|e| truthy(get(e, "installed"))) {
            return equip(first);
        }
    }
    let mut pick: Option<&Value> = None;
    if !n.cats.is_empty() {
        let packs = list.get("packs").and_then(Value::as_array).cloned().unwrap_or_default();
        let pack = models::pack_for(&packs, vram, integrated, false, 0.0);
        let from_pack = pack.as_ref().and_then(|p| {
            js::concat_list(get(p, "models")).iter().filter_map(|id| models.iter().find(|m| m["id"] == *id)).find(|m| {
                let slots = js::at(p, &["slots", m["id"].as_str().unwrap_or("")]).filter(|v| truthy(Some(v))).map(|v| js::concat_list(Some(v))).unwrap_or_else(|| vec![json!(n.slot)]);
                able(m) && runs(m) && slots.iter().any(|s| s == n.slot)
            })
        });
        let fits = |m: &Value| vram == 0.0 || !truthy(get(m, "vramGB")) || num_or_nan(get(m, "vramGB")) <= vram;
        pick = from_pack.or_else(|| {
            let mut c: Vec<&Value> = models.iter().filter(|m| able(m) && runs(m)).collect();
            c.sort_by(|a, b| {
                let f = (fits(b) as i32 - fits(a) as i32) as f64;
                let r = rank(a) - rank(b);
                let s = num_or_nan(get(a, "sizeGB")) - num_or_nan(get(b, "sizeGB"));
                order(if f != 0.0 { f } else if r != 0.0 { r } else { s })
            });
            c.first().copied()
        });
        if pick.is_some_and(|p| !fits(p)) {
            let mut c: Vec<&Value> = models.iter().filter(|m| able(m) && runs(m)).collect();
            c.sort_by(|a, b| order(num_or_nan(get(a, "sizeGB")) - num_or_nan(get(b, "sizeGB"))));
            pick = c.first().copied();
        }
        if pick.is_none() {
            let blocked = models.iter().find(|m| able(m) && !runs(m));
            let why = blocked.and_then(|b| engines.iter().find(|e| e.get("name") == b.get("needs"))).map(|e| js::string_or_empty(get(e, "note"))).unwrap_or_default();
            return none(if why.is_empty() { format!("There's no {} in my catalogue for this replicant matrix yet.", n.what) } else { why });
        }
    } else if !n.model.is_empty() {
        pick = models.iter().find(|m| m["id"] == n.model);
    }
    if let Some(e) = eng.filter(|e| e.get("available") == Some(&json!(false))) {
        let note = js::string_or_empty(get(e, "note"));
        return none(if note.is_empty() { format!("{} doesn't run on this replicant matrix yet.", js::string(get(e, "name"))) } else { note });
    }
    let mut ids: Vec<Value> = Vec::new();
    let mut items: Vec<Value> = Vec::new();
    if let Some(p) = pick.filter(|p| !installed(p)) {
        ids.push(p["id"].clone());
        items.push(json!({ "id": p["id"], "name": p["name"], "sizeGB": js::or(get(p, "sizeGB"), &json!(0)), "license": js::or(get(p, "license"), &json!("")) }));
    }
    let mut eng_ids = engines_for(&pick.into_iter().collect::<Vec<_>>(), engines);
    if let Some(e) = eng {
        let id = format!("engine:{}", js::string(get(e, "id")));
        if !truthy(get(e, "installed")) && !eng_ids.contains(&id) {
            eng_ids.insert(0, id);
        }
    }
    for id in eng_ids {
        let Some(e) = engines.iter().find(|x| format!("engine:{}", js::string(get(x, "id"))) == id) else { continue };
        ids.insert(0, json!(id));
        items.insert(0, json!({ "id": id, "name": e["name"], "sizeGB": js::or(get(e, "sizeGB"), &json!(0)), "engine": true }));
    }
    if ids.is_empty() {
        if let Some(p) = pick {
            return equip(p);
        }
    }
    let total: f64 = items.iter().map(|i| i["sizeGB"].as_f64().unwrap_or(0.0)).sum();
    let size_gb = js::round(total * 10.0) / 10.0;
    let free = get(hw, "freeGB").filter(|v| !v.is_null()).and_then(Value::as_f64);
    let pick_vram = pick.map(|p| num_or_nan(get(p, "vramGB"))).filter(|v| !v.is_nan() && *v != 0.0);
    let slow = pick_vram.is_some_and(|v| vram != 0.0 && v > vram);
    let note = if slow {
        "It's bigger than your graphics card, so it will be slow."
    } else if vram == 0.0 && pick_vram.is_some() {
        "There's no graphics card here, so it will be slow."
    } else {
        ""
    };
    let mut equip_map = Map::new();
    if let Some(p) = pick {
        equip_map.insert(js::string(get(p, "id")), json!([n.slot]));
    }
    json!({
        "need": n.key, "kind": "download", "say": n.say, "what": n.what, "slot": n.slot, "items": items, "ids": ids,
        "sizeGB": js::num(size_gb), "size": gb(size_gb), "freeGB": free.map(js::num).unwrap_or(Value::Null),
        "short": match free { Some(f) if f < size_gb + 2.0 => js::num((size_gb + 2.0 - f).ceil()), _ => json!(0) },
        "note": note, "equip": equip_map
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_bob_writes_them() {
        assert_eq!(gb(0.0004), "1 MB");
        assert_eq!(gb(0.25), "250 MB");
        assert_eq!(gb(2.5), "2.5 GB");
        assert_eq!(gb(12.5), "13 GB");
    }

    #[test]
    fn plans_a_download_with_its_engine_first() {
        let list = json!({
            "packs": [{ "id": "p", "minVramGB": 0, "models": ["img"] }],
            "models": [
                { "id": "img", "name": "Painter", "category": "images", "sizeGB": 6.5, "vramGB": 8, "status": { "state": "missing" }, "files": [] , "needs": "sd" },
                { "id": "gated", "name": "Gated", "category": "images", "gated": true, "status": { "state": "installed" } }
            ],
            "engines": [{ "id": "sdcpp", "name": "sd", "installed": false, "sizeGB": 0.1 }]
        });
        let p = plan_for(need("pictures").unwrap(), &list, &json!({ "freeGB": 7, "vramGB": null }));
        assert_eq!(p["kind"], "download");
        assert_eq!(p["ids"], json!(["engine:sdcpp", "img"]));
        assert_eq!(p["size"], "6.6 GB");
        assert_eq!(p["short"], 2);
        assert_eq!(p["note"], "There's no graphics card here, so it will be slow.");
        let here = json!({ "models": [{ "id": "v", "name": "Voice", "category": "speech", "status": { "state": "installed" } }], "engines": [] });
        assert_eq!(plan_for(need("voice").unwrap(), &here, &json!({}))["kind"], "equip");
    }
}
