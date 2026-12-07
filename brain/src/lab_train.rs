// Training the whole model on a rented card, every expert included (the Lab gap list's item 8; between-projects
// ask A5). Lightsmith writes the plan, sizes the cards and shows which model families the Forge can train. The
// training itself is the Forge's (the Models project's rental kit): it says which families it can train in its own
// forge/train-support.json, and until a family is marked there its training plans can be saved but never started.
//
// Lightsmith-only: Bob's Lab has no such step, so nothing here is in the parity goldens. Off by default: nothing
// changes in a plan unless the form's "Train the whole model first" is ticked.

use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::OnceLock;

/// data/train-families.json, read once.
pub fn table() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/train-families.json")).expect("train-families.json is valid"))
}

/// The three ways the Forge can teach a model, as the plan names them, with what the screens call them.
pub const WAYS: [(&str, &str); 3] = [("lora", "Light (LoRA)"), ("full", "Every weight, every expert"), ("frozen", "Experts left alone")];

fn way_name(way: &str) -> &'static str {
    WAYS.iter().find(|(id, _)| *id == way).map(|(_, n)| *n).unwrap_or("that way")
}

/// One model family: its id, its everyday name and whether it is a mixture of experts.
#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub id: String,
    pub name: String,
    pub moe: Option<bool>,
}

/// The family a model belongs to, from its architecture, model type and name (any may be empty). A model that
/// matches none is still a family: its own architecture name (or "unknown"), never hidden.
pub fn family_of(arch: &str, model_type: &str, name: &str) -> Family {
    let hay = format!("{arch} {model_type} {name}").to_lowercase();
    for f in table()["families"].as_array().into_iter().flatten() {
        let hit = f["match"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|m| hay.contains(m));
        if hit {
            return Family { id: js::string(Some(&f["id"])), name: js::string(Some(&f["name"])), moe: f["moe"].as_bool() };
        }
    }
    let own = if !arch.trim().is_empty() { arch.trim() } else { model_type.trim() };
    if own.is_empty() {
        Family { id: "unknown".into(), name: "an unknown kind".into(), moe: None }
    } else {
        Family { id: format!("other:{}", own.to_lowercase()), name: own.to_string(), moe: None }
    }
}

/// The biggest "<number>B" in a model's name (Qwen3.6-35B-A3B is 35), the size when nothing better is known.
pub fn params_from_name(name: &str) -> Option<f64> {
    let b = name.as_bytes();
    let mut best: Option<f64> = None;
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'.') {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let after_ok = i + 1 >= b.len() || !b[i + 1].is_ascii_alphanumeric();
            if i < b.len() && (b[i] == b'B' || b[i] == b'b') && after_ok {
                if let Ok(n) = name[start..i].parse::<f64>() {
                    if n > 0.0 && best.is_none_or(|x| n > x) {
                        best = Some(n);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    best
}

/// The Forge's forge/train-support.json (Models writes it), or Null when the Forge has none yet.
pub fn support(forge_dir: &str) -> Value {
    if forge_dir.is_empty() {
        return Value::Null;
    }
    js::read_json_strict(&Path::new(forge_dir).join("forge").join("train-support.json")).filter(Value::is_object).unwrap_or(Value::Null)
}

/// Whether the Forge says it can train `family` this way. Nothing is ready until the Forge's file says so.
pub fn ready(support: &Value, family: &str, way: &str) -> bool {
    get(support, "families").and_then(|f| get(f, family)).and_then(|f| get(f, way)) == Some(&json!(true))
}

/// The Forge's note on a family, if it wrote one.
fn note_of(support: &Value, family: &str) -> String {
    js::string_or_empty(get(support, "families").and_then(|f| get(f, family)).and_then(|f| get(f, "note")))
}

/// A number for sizing full training: the Forge's own when it gives one, else Lightsmith's starting number.
fn full_number(support: &Value, k: &str) -> f64 {
    let own = js::number(get(support, "full").and_then(|f| get(f, k)));
    if own.is_finite() && own > 0.0 {
        own
    } else {
        table()["full"][k].as_f64().unwrap_or(0.0)
    }
}

/// What training every weight of a model needs on rented cards.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    /// Card memory the run needs, in GB.
    pub memory_gb: f64,
    /// The card size picked ("80", "141"), as forge-tables.json rent.cards names it.
    pub card: String,
    pub card_name: String,
    /// How many of those cards, on one machine.
    pub cards: u32,
    /// Dollars an hour for all of them.
    pub per_hour: f64,
    /// True when even the biggest cards need more than one machine holds.
    pub too_big: bool,
    /// The rental service's names for the picked card.
    pub gpus: Vec<String>,
}

/// The cheapest way to hold `params_b` billion weights in full training: the fewest dollars an hour over the card
/// sizes allowed, at most maxCards on one machine. When none fits, the biggest card at the count it would need.
pub fn full_need(params_b: f64, support: &Value) -> Need {
    let memory_gb = (params_b * full_number(support, "bytesPerParam") * full_number(support, "headroom")).ceil();
    let max_cards = full_number(support, "maxCards").max(1.0) as u32;
    let cards_tbl = &crate::forge::tables()["rent"]["cards"];
    let sizes: Vec<String> = table()["full"]["cards"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let mut best: Option<Need> = None;
    let mut biggest: Option<Need> = None;
    for key in sizes {
        let c = &cards_tbl[key.as_str()];
        let gb: f64 = key.parse().unwrap_or(0.0);
        if gb <= 0.0 {
            continue;
        }
        let n = (memory_gb / gb).ceil().max(1.0) as u32;
        let per = c["perHour"].as_f64().unwrap_or(0.0);
        let need = Need {
            memory_gb,
            card: key.clone(),
            card_name: js::string(Some(&c["name"])),
            cards: n,
            per_hour: (per * n as f64 * 100.0).round() / 100.0,
            too_big: n > max_cards,
            gpus: c["runpod"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
        };
        if !need.too_big && best.as_ref().is_none_or(|b| need.per_hour < b.per_hour) {
            best = Some(need.clone());
        }
        if biggest.as_ref().is_none_or(|b: &Need| gb > b.card.parse::<f64>().unwrap_or(0.0)) {
            biggest = Some(need);
        }
    }
    best.or(biggest).unwrap_or(Need { memory_gb, card: String::new(), card_name: String::new(), cards: 0, per_hour: 0.0, too_big: true, gpus: vec![] })
}

/// What the plan knows about the model it starts from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Teacher {
    /// Its Hugging Face name or the Forge's name for it.
    pub name: String,
    pub arch: String,
    pub model_type: String,
    /// Billions of weights, when known.
    pub params_b: Option<f64>,
}

/// The form's "Train the whole model first" as the plan's train_teacher (the Forge's build 17 shape: name, nickname,
/// hours, experts, epochs), plus the family and the cards so the Forge and the purchase card can read them. Adds
/// nothing unless the box is ticked. Returns the hours it adds to the run.
pub fn to_plan(train: Option<&Value>, teacher: &Teacher, teach_hours: f64, support: &Value, plan: &mut Map<String, Value>, problems: &mut Vec<String>, notes: &mut Vec<String>) -> f64 {
    let Some(t) = train.filter(|t| get(t, "on") == Some(&json!(true))) else {
        return 0.0;
    };
    let word = |v: Option<&Value>, max: usize| -> String {
        let s = js::string_or_empty(v);
        let kept: String = s.chars().filter(|c| js::word(*c) || matches!(c, ' ' | '.' | '-')).collect();
        js::slice(js::trim(&kept), max)
    };
    let num = |v: Option<&Value>, lo: f64, hi: f64, d: f64| -> f64 {
        let n = js::number(v);
        if n.is_finite() && n != 0.0 {
            n.max(lo).min(hi)
        } else {
            d
        }
    };
    let name = word(get(t, "name"), 24);
    let name = if name.is_empty() { "trained".to_string() } else { name };
    let experts = js::str_in(get(t, "experts"), &["lora", "full", "frozen"]).unwrap_or("lora").to_string();
    let epochs = num(get(t, "epochs"), 0.25, 3.0, 1.0);
    let fam = family_of(&teacher.arch, &teacher.model_type, &teacher.name);
    let mut o = Map::new();
    o.insert("name".into(), json!(name));
    let nick = word(get(t, "nickname"), 24);
    if !nick.is_empty() {
        o.insert("nickname".into(), json!(nick));
    }
    o.insert("experts".into(), json!(experts));
    o.insert("epochs".into(), js::num(epochs));
    o.insert("family".into(), json!(fam.id));
    // A whole-model pass over the lessons: the same rate as teaching a cut model back, a third more so an epoch is
    // never cut short. Unproven in our lab, as we have yet to test.
    let est = (teach_hours * epochs * 1.33 * 2.0).ceil() / 2.0;
    let hours = num(get(t, "hours"), 0.5, 72.0, 0.0).max(est);
    o.insert("hours".into(), js::num(hours));
    if teacher.name.is_empty() {
        problems.push("Train the whole model first: choose the model to start from.".into());
    }
    if experts == "full" {
        match teacher.params_b.filter(|p| *p > 0.0) {
            None => problems.push(format!(
                "Train the whole model first: the Lab can't tell how big {} is, so it can't size the cards for training every weight. Start from a model on Hugging Face and press Look it up.",
                if teacher.name.is_empty() { "the model" } else { teacher.name.as_str() }
            )),
            Some(p) => {
                let need = full_need(p, support);
                o.insert("memory_gb".into(), js::num(need.memory_gb));
                o.insert("card".into(), json!(need.card));
                o.insert("cards".into(), json!(need.cards));
                o.insert("gpus".into(), json!(need.gpus));
                let moe = if fam.moe == Some(true) { ", every expert included" } else { "" };
                notes.push(format!(
                    "Training every weight of {} ({}B{moe}) needs about {} GB of card memory: {} x {}{} at about ${} an hour. Unproven in our lab, as we have yet to test.",
                    teacher.name,
                    js::num_text(p),
                    js::num_text(need.memory_gb),
                    need.cards,
                    need.card_name,
                    if need.cards == 1 { "" } else { "s" },
                    js::num_text(need.per_hour)
                ));
                if need.too_big {
                    notes.push(format!(
                        "That is more than one rented machine holds (at most {} cards), so this plan can be saved but not started until the Forge can spread a run over machines.",
                        js::num_text(full_number(support, "maxCards"))
                    ));
                }
            }
        }
    }
    if !ready(support, &fam.id, &experts) {
        notes.push(format!(
            "{} models are not yet trainable this way ({}): the Models project hasn't marked the family supported in the Forge. The plan can be saved, and it can start once they do.",
            first_upper(&fam.name),
            way_name(&experts)
        ));
    }
    notes.push(format!("{name} is trained on every lesson first, then becomes the teacher for the rest of the run. Lessons teach skills and style; facts come from lookup, never from training."));
    plan.insert("train_teacher".into(), Value::Object(o));
    hours
}

fn first_upper(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Why a saved plan that trains the whole model can't start yet (none when it has no train_teacher).
pub fn start_problems(plan: &Value, support: &Value) -> Vec<String> {
    let Some(t) = get(plan, "train_teacher").filter(|t| t.is_object()) else {
        return vec![];
    };
    let mut p = vec![];
    let way = js::str_in(get(t, "experts"), &["lora", "full", "frozen"]).unwrap_or("lora");
    let fam = js::string_or_empty(get(t, "family"));
    let hours = js::number(get(t, "hours"));
    if hours.is_nan() || hours <= 0.0 {
        p.push("Training the whole model needs a time limit; save the plan again from the form.".into());
    }
    if support.is_null() {
        p.push("The Forge hasn't said which model families it can train (its forge/train-support.json is missing). The plan stays saved until the Models project adds it.".into());
    } else if fam.is_empty() || !ready(support, &fam, way) {
        let shown = family_name(&fam);
        p.push(format!("The Forge can't train {shown} models this way yet ({}). The plan stays saved until the Models project marks the family supported.", way_name(way)));
    }
    if way == "full" {
        let cards = js::number(get(t, "cards"));
        if !cards.is_finite() || cards < 1.0 {
            p.push("Training every weight needs the model's size; save the plan again from the form.".into());
        } else {
            let max = full_number(support, "maxCards");
            if cards > max {
                p.push(format!("Training every weight of this model needs {} cards, more than one rented machine holds ({}). The plan stays saved until the Forge can spread a run over machines.", js::num_text(cards), js::num_text(max)));
            } else if cards > 1.0 && get(support, "full").and_then(|f| get(f, "multiCard")) != Some(&json!(true)) {
                p.push(format!("Training every weight of this model needs {} cards on one machine, and the Forge rents one card at a time today. The plan stays saved until the Forge update.", js::num_text(cards)));
            }
        }
    }
    p
}

/// What the form shows beside "Train the whole model first" once the plan is checked: the family, whether the Forge
/// can train it this way, and the cards. None when the plan doesn't train the whole model.
pub fn check_view(plan: &Value, support: &Value) -> Option<Value> {
    let t = get(plan, "train_teacher").filter(|t| t.is_object())?;
    let way = js::str_in(get(t, "experts"), &["lora", "full", "frozen"]).unwrap_or("lora");
    let fam = js::string_or_empty(get(t, "family"));
    let card = js::string_or_empty(get(t, "card"));
    let c = &crate::forge::tables()["rent"]["cards"][card.as_str()];
    let cards = js::number(get(t, "cards"));
    let per = c["perHour"].as_f64().unwrap_or(0.0) * if cards.is_finite() { cards } else { 0.0 };
    Some(json!({
        "family": fam, "familyName": family_name(&fam), "way": way, "wayName": way_name(way),
        "ready": ready(support, &fam, way) && start_problems(plan, support).is_empty(),
        "memory_gb": get(t, "memory_gb").cloned().unwrap_or(Value::Null), "cards": get(t, "cards").cloned().unwrap_or(json!(0)),
        "card": card, "cardName": c.get("name").cloned().unwrap_or(json!("")), "perHour": js::num((per * 100.0).round() / 100.0),
    }))
}

/// A family id as the screens name it.
fn family_name(id: &str) -> String {
    if let Some(f) = table()["families"].as_array().into_iter().flatten().find(|f| f["id"] == id) {
        return js::string(Some(&f["name"]));
    }
    match id.strip_prefix("other:") {
        Some(a) => a.to_string(),
        None => "this kind of".into(),
    }
}

/// Every family with where each way stands, for the training screens. No family is hidden: a family the Forge hasn't
/// marked shows "Not yet trainable" for each way.
pub fn families_view(support: &Value) -> Value {
    let mut rows: Vec<Value> = table()["families"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let id = js::string(Some(&f["id"]));
            let ways: Map<String, Value> = WAYS.iter().map(|(w, _)| (w.to_string(), json!(if ready(support, &id, w) { "ready" } else { "not yet" }))).collect();
            json!({ "id": id, "name": f["name"], "moe": f["moe"], "ways": ways, "note": note_of(support, &id) })
        })
        .collect();
    // Families the Forge marked that Lightsmith has no row for (another architecture) are shown too.
    if let Some(Value::Object(own)) = get(support, "families") {
        for (id, v) in own {
            if rows.iter().any(|r| r["id"] == id.as_str()) {
                continue;
            }
            let ways: Map<String, Value> = WAYS.iter().map(|(w, _)| (w.to_string(), json!(if get(v, w) == Some(&json!(true)) { "ready" } else { "not yet" }))).collect();
            rows.push(json!({ "id": id, "name": family_name(id), "moe": Value::Null, "ways": ways, "note": js::string_or_empty(get(v, "note")) }));
        }
    }
    json!({
        "ways": WAYS.iter().map(|(id, n)| json!({ "id": id, "name": n })).collect::<Vec<_>>(),
        "families": rows,
        "supportFound": !support.is_null(),
        "full": { "bytesPerParam": js::num(full_number(support, "bytesPerParam")), "headroom": js::num(full_number(support, "headroom")), "maxCards": js::num(full_number(support, "maxCards")), "multiCard": get(support, "full").and_then(|f| get(f, "multiCard")) == Some(&json!(true)) },
    })
}

/// GET /api/lab/train-families: every model family and which ways the Forge can train it.
pub fn get_families(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let dir = crate::lab_pages::forge_dir(&cfg, &b.machine);
    Reply::ok(families_view(&support(&dir)))
}

/// The teacher as the form and the base plan describe it.
pub fn teacher_of(form: &Value, plan: &Map<String, Value>) -> Teacher {
    let src = get(form, "brain").and_then(|b| get(b, "source"));
    let pick = js::string_or_empty(get(form, "brain").and_then(|b| get(b, "pick")));
    let base_name = js::string_or_empty(plan.get("teacher"));
    if pick == "source" && get(src.unwrap_or(&Value::Null), "kind") == Some(&json!("hf")) {
        let s = src.unwrap();
        let name = js::string_or_empty(get(s, "repo"));
        let p = js::number(get(s, "paramsB"));
        return Teacher {
            arch: js::string_or_empty(get(s, "arch")),
            model_type: js::string_or_empty(get(s, "modelType")),
            params_b: if p.is_finite() && p > 0.0 { Some(p) } else { params_from_name(&name) },
            name,
        };
    }
    if let Some(n) = pick.strip_prefix("forge:") {
        // A model the Forge made: its family is its teacher's; its size is unknown (a cut has fewer weights).
        return Teacher { name: n.to_string(), arch: String::new(), model_type: String::new(), params_b: None }.with_family_hint(&base_name);
    }
    if pick == "source" {
        let v = js::string_or_empty(src.and_then(|s| get(s, "value")));
        return Teacher { name: v, ..Teacher::default() };
    }
    if !truthy(plan.get("teacher")) {
        return Teacher::default();
    }
    Teacher { params_b: params_from_name(&base_name), name: base_name, ..Teacher::default() }
}

impl Teacher {
    fn with_family_hint(mut self, base: &str) -> Self {
        self.model_type = base.to_string();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_found_and_none_is_hidden() {
        assert_eq!(family_of("Qwen3_5MoeForConditionalGeneration", "qwen3_5_moe", "Qwen/Qwen3.6-35B-A3B").id, "qwen3.5");
        assert_eq!(family_of("", "", "Qwen/Qwen3-235B-A22B").id, "qwen3-moe");
        assert_eq!(family_of("Qwen3ForCausalLM", "qwen3", "Qwen/Qwen3-8B").id, "qwen3");
        assert_eq!(family_of("DeepseekV3ForCausalLM", "deepseek_v3", "moonshotai/Kimi-K2").id, "deepseek");
        assert_eq!(family_of("GptOssForCausalLM", "gpt_oss", "openai/gpt-oss-120b").id, "gpt-oss");
        let other = family_of("FalconH1ForCausalLM", "falcon_h1", "x/y");
        assert_eq!((other.id.as_str(), other.name.as_str()), ("other:falconh1forcausallm", "FalconH1ForCausalLM"));
        assert_eq!(family_of("", "", "").id, "unknown");
    }

    #[test]
    fn sizes_come_from_names() {
        assert_eq!(params_from_name("Qwen/Qwen3.6-35B-A3B"), Some(35.0));
        assert_eq!(params_from_name("openai/gpt-oss-120b"), Some(120.0));
        assert_eq!(params_from_name("Qwen/Qwen2.5-0.5B-Instruct"), Some(0.5));
        assert_eq!(params_from_name("Llama-3.1-8B"), Some(8.0));
        assert_eq!(params_from_name("no-size"), None);
    }

    #[test]
    fn cards_are_sized_for_every_weight() {
        // 35B x 6 bytes x 1.2 = 252 GB: 2 x 141 GB ($10) beats 4 x 80 GB ($14).
        let n = full_need(35.0, &Value::Null);
        assert_eq!((n.memory_gb, n.card.as_str(), n.cards, n.per_hour, n.too_big), (252.0, "141", 2, 10.0, false));
        // 8B fits one 80 GB card.
        let n = full_need(8.0, &Value::Null);
        assert_eq!((n.card.as_str(), n.cards), ("80", 1));
        // 1T needs more than one machine even on the biggest cards.
        let n = full_need(1000.0, &Value::Null);
        assert!(n.too_big);
        assert_eq!(n.card, "141");
        // The Forge's own numbers win.
        let s = json!({ "full": { "bytesPerParam": 2, "headroom": 1 } });
        assert_eq!(full_need(35.0, &s).memory_gb, 70.0);
    }

    #[test]
    fn nothing_is_ready_until_the_forge_says_so() {
        let v = families_view(&Value::Null);
        assert_eq!(v["supportFound"], json!(false));
        assert!(v["families"].as_array().unwrap().iter().all(|f| f["ways"].as_object().unwrap().values().all(|w| w == "not yet")));
        let s = json!({ "families": { "qwen3.5": { "full": true, "note": "8 cards" }, "other:falconh1forcausallm": { "lora": true } } });
        let v = families_view(&s);
        let q = v["families"].as_array().unwrap().iter().find(|f| f["id"] == "qwen3.5").unwrap();
        assert_eq!((q["ways"]["full"].as_str(), q["ways"]["lora"].as_str(), q["note"].as_str()), (Some("ready"), Some("not yet"), Some("8 cards")));
        assert!(v["families"].as_array().unwrap().iter().any(|f| f["id"] == "other:falconh1forcausallm" && f["ways"]["lora"] == "ready"));
    }

    fn form(experts: &str) -> Value {
        json!({ "brain": { "pick": "source", "source": { "kind": "hf", "repo": "Qwen/Qwen3.6-35B-A3B", "arch": "Qwen3_5MoeForConditionalGeneration", "paramsB": 35 } },
                "train": { "on": true, "name": "35Bob!", "experts": experts, "epochs": 1 } })
    }

    #[test]
    fn the_plan_trains_every_expert_only_when_ticked() {
        let mut plan = Map::new();
        let (mut p, mut n) = (vec![], vec![]);
        let off = json!({ "train": { "on": false } });
        assert_eq!(to_plan(get(&off, "train"), &Teacher::default(), 10.0, &Value::Null, &mut plan, &mut p, &mut n), 0.0);
        assert!(plan.is_empty() && p.is_empty() && n.is_empty());

        let f = form("full");
        let t = teacher_of(&f, &plan);
        assert_eq!((t.name.as_str(), t.params_b), ("Qwen/Qwen3.6-35B-A3B", Some(35.0)));
        let h = to_plan(get(&f, "train"), &t, 10.0, &Value::Null, &mut plan, &mut p, &mut n);
        assert_eq!(h, 13.5);
        let tt = &plan["train_teacher"];
        assert_eq!(tt["name"], "35Bob");
        assert_eq!(tt["experts"], "full");
        assert_eq!(tt["family"], "qwen3.5");
        assert_eq!((tt["cards"].clone(), tt["card"].clone()), (json!(2), json!("141")));
        assert!(p.is_empty(), "{p:?}");
        assert!(n.iter().any(|x| x.contains("252 GB") && x.contains("every expert included")));
        assert!(n.iter().any(|x| x.contains("not yet trainable")));

        // Saved, but not started: no support file, then not marked, then marked but one card at a time.
        let saved = Value::Object(plan.clone());
        assert!(start_problems(&saved, &Value::Null)[0].contains("train-support.json is missing"));
        let not_marked = json!({ "families": { "qwen3.5": { "lora": true } } });
        assert!(start_problems(&saved, &not_marked).iter().any(|x| x.contains("can't train Qwen 3.5 and 3.6 models this way yet")));
        let one_card = json!({ "families": { "qwen3.5": { "full": true } } });
        let pr = start_problems(&saved, &one_card);
        assert_eq!(pr.len(), 1);
        assert!(pr[0].contains("one card at a time"));
        let multi = json!({ "families": { "qwen3.5": { "full": true } }, "full": { "multiCard": true } });
        assert!(start_problems(&saved, &multi).is_empty());
        let shown = check_view(&saved, &multi).unwrap();
        assert_eq!((shown["ready"].clone(), shown["familyName"].clone(), shown["perHour"].clone(), shown["cardName"].clone()), (json!(true), json!("Qwen 3.5 and 3.6"), json!(10), json!("141 GB card")));
        assert_eq!(check_view(&saved, &one_card).unwrap()["ready"], json!(false));
        // A plan with no train_teacher is untouched.
        assert!(start_problems(&json!({ "rungs": [] }), &Value::Null).is_empty());
    }

    #[test]
    fn the_forge_form_writes_a_whole_model_run() {
        let base = json!({ "teacher": "Qwen/Qwen3.6-35B-A3B", "rungs": [] });
        // Ticked with no models to make: a teach-it run, no "Add at least one brain" problem.
        let f = json!({ "rungs": [], "train": { "on": true, "name": "35Bob", "experts": "full" }, "hours_max": 40, "dollars_max": 400 });
        let m = crate::forge::make_forge_plan(&f, &base, &[], &[], &[], &Value::Null).unwrap();
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        assert_eq!(m.plan["train_teacher"]["experts"], "full");
        assert_eq!(m.plan["train_teacher"]["cards"], json!(2));
        assert!(m.hours > 1.5);
        // Not ticked: the plan is what it always was.
        let f = json!({ "rungs": [], "train": { "on": false } });
        let m = crate::forge::make_forge_plan(&f, &base, &[], &[], &[], &Value::Null).unwrap();
        assert!(m.plan.get("train_teacher").is_none());
        assert!(m.problems.iter().any(|p| p == "Add at least one brain to make."));
    }

    #[test]
    fn a_model_of_unknown_size_is_not_sized_by_guess() {
        let mut plan = Map::new();
        let (mut p, mut n) = (vec![], vec![]);
        let f = json!({ "brain": { "pick": "forge:24Bob" }, "train": { "on": true, "experts": "full" } });
        plan.insert("teacher".into(), json!("Qwen/Qwen3.6-35B-A3B"));
        let t = teacher_of(&f, &plan);
        assert_eq!(t.params_b, None);
        assert_eq!(family_of(&t.arch, &t.model_type, &t.name).id, "qwen3.5");
        to_plan(get(&f, "train"), &t, 10.0, &Value::Null, &mut plan, &mut p, &mut n);
        assert!(p[0].contains("can't tell how big 24Bob is"));
    }
}
