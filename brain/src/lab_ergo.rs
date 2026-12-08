// Ergo in the Forge plan (Lightsmith, 7 Dec 2026; asked by the Models project for its "Wicked Ergo" build). Amazon's Ergo
// 1.1T-A55B never fits one card, so a plan whose teacher is Ergo rents 8 of the biggest cards on one machine for every
// step, and the Forge lays the model over all of them (model-lab/forge/pod/ergo.py, run.sh). Here: finding Ergo, the
// plan's fields (plan.ergo, plan.cards, plan.gpus), whether a cut model's heal fits those cards, the measure-only run
// (per-expert picks, REAP scores and output similarity, no cut), and what the purchase card shows.
//
// Nothing here rents: the purchase card does, only when the owner presses it with the cost shown. Off by default in the
// sense that nothing changes for any other model. The sizes are worked from Ergo's config (transformers' ErgoConfig).
// The working numbers (headroom, similarity words, counting chunks, LoRA ranks, merge rule) are the Models project's,
// from Bob PR 474 app/model-lab/specs/ergo/lab-numbers.md (8 Dec 2026); unproven in our lab, as we have yet to test.

use crate::js::{self, get, truthy};
use crate::lab_train::{family_of, Teacher};
use serde_json::{json, Map, Value};

/// Ergo's shape (Amazon-FMR/Ergo config.json; transformers' ErgoConfig defaults).
pub const WIDTH: f64 = 8192.0;
pub const NEURONS: f64 = 4096.0;
pub const EXPERTS: f64 = 256.0;
pub const PICKED: f64 = 8.0;
pub const MOE_LAYERS: f64 = 63.0;
/// Everything but the routed experts, in billions: word table and output (2 x 262144 x 8192), attention (64 layers),
/// the dense first layer and the 63 shared experts. About 23B.
pub const REST_B: f64 = 23.0;
/// Cards an Ergo run rents, all on one machine, and their size (forge-tables.json rent.cards).
pub const CARDS: u32 = 8;
pub const CARD: &str = "141";
/// Room over the weights for a LoRA heal (words, scores, the small new parts and their optimiser), and the GB each card
/// keeps free besides (Models: x1.2 + 6 GB a card).
pub const HEADROOM: f64 = 1.2;
pub const CARD_SPARE_GB: f64 = 6.0;
/// Words a layer kept for the output similarity (count.py --similar).
pub const SIMILAR_WORDS: u32 = 2048;
/// Counting text (count.py --chunks): 1,024 chunks of 2,048 words, 40% from the neutral mix, the rest heal lessons.
pub const CHUNKS: u32 = 1024;
pub const CHUNK_WORDS: u32 = 2048;
pub const GENERAL_SHARE: f64 = 0.4;
/// Layers that keep more than the rest (the edge layers; Models' merge rule): the plan's highest keep count (Models,
/// 8 Dec, changed from "all 256" because spare-slot padding then made every layer hold all 256 slots on disk and no BF16
/// heal could fit). A cut file holds that many slots in every layer, so it decides whether the BF16 heal fits.
pub const WHOLE_LAYERS: [u32; 4] = [1, 2, 62, 63];
/// Merge rule: fold a dropped expert only into a kept one at least this alike, at most this many into one kept expert,
/// blended by REAP mass.
pub const MIN_SIMILAR: f64 = 0.6;
pub const MAX_FOLDS: u32 = 3;
/// 4-bit frozen experts: half a byte a weight plus one BF16 scale per 64.
pub const Q4_BYTES: f64 = 0.5 + 2.0 / 64.0;
/// The expert LoRA (rank 8 on up and down of every slot, float32, with its gradient and two optimiser moments), in GB.
pub fn expert_lora_gb() -> f64 {
    EXPERTS * MOE_LAYERS * 2.0 * 8.0 * (WIDTH + NEURONS) * 16.0 / 1e9
}
/// Drive: the BF16 release (2.2 TB), a cut beside it (all 256 slots a layer when edge layers stay whole) and the healed
/// copy while it is written.
pub const DISK_GB: u32 = 7000;
/// The release the Forge reads: transformers can't count or train on the MXFP4 one.
pub const BF16_REPO: &str = "Amazon-FMR/Ergo-bf16";

/// Weights in billions with `kept` routed experts in each MoE layer.
pub fn params_b(kept: f64) -> f64 {
    REST_B + kept * MOE_LAYERS * 2.0 * WIDTH * NEURONS / 1e9
}

/// GB a LoRA heal needs for a model keeping `kept` experts: BF16 weights (2 bytes) times the headroom.
pub fn heal_gb(kept: f64) -> f64 {
    params_b(kept) * 2.0 * HEADROOM
}

/// GB a LoRA heal with the routed experts frozen in 4 bits needs (only the kept slots are stored): the rest in BF16
/// and the 4-bit experts times the headroom, plus the expert LoRA and its optimiser.
pub fn heal4_gb(kept: f64) -> f64 {
    (REST_B * 2.0 + (params_b(kept) - REST_B) * Q4_BYTES) * HEADROOM + expert_lora_gb()
}

/// GB the rented machine gives a heal: every card less its spare.
pub fn room_gb() -> f64 {
    CARDS as f64 * (card_gb() - CARD_SPARE_GB)
}

fn card_gb() -> f64 {
    crate::forge::tables()["rent"]["cards"][CARD]["vastGB"].as_f64().unwrap_or(141.0)
}

/// The most experts a layer can keep and still be healed on the rented machine.
pub fn heal_max_keep() -> u32 {
    let room = room_gb() / (2.0 * HEADROOM);
    (((room - REST_B) * 1e9 / (MOE_LAYERS * 2.0 * WIDTH * NEURONS)).floor().max(0.0) as u32).min(EXPERTS as u32)
}

pub fn per_hour() -> f64 {
    crate::forge::tables()["rent"]["cards"][CARD]["perHour"].as_f64().unwrap_or(5.0) * CARDS as f64
}

pub fn is_ergo(t: &Teacher) -> bool {
    family_of(&t.arch, &t.model_type, &t.name).id == "ergo"
}

/// Adds the Ergo fields to a plan whose teacher is Ergo, with its problems and notes. Any other teacher: the plan is
/// left as it was (and any stale Ergo fields are taken out). `measure` is the form's "Measure the experts only".
pub fn to_plan(form: &Value, teacher: &Teacher, plan: &mut Map<String, Value>, problems: &mut Vec<String>, notes: &mut Vec<String>) {
    if !is_ergo(teacher) {
        plan.shift_remove("ergo");
        return;
    }
    let measure = get(form, "ergo").and_then(|e| get(e, "measure")) == Some(&json!(true));
    let rungs: Vec<Value> = plan.get("rungs").and_then(Value::as_array).cloned().unwrap_or_default();
    // the edge layers keep the plan's highest keep count (a rung's keep, or a coverage rung's cap); none: every expert
    let edge = rungs
        .iter()
        .flat_map(|r| [js::number(get(r, "keep")), js::number(get(r, "max"))])
        .filter(|n| n.is_finite() && *n > 0.0)
        .fold(0.0_f64, f64::max);
    let mut o = Map::new();
    o.insert("similar_words".into(), json!(SIMILAR_WORDS));
    o.insert("chunks".into(), json!(CHUNKS));
    o.insert("chunk_words".into(), json!(CHUNK_WORDS));
    o.insert("general_share".into(), json!(GENERAL_SHARE));
    o.insert("whole_layers".into(), json!(WHOLE_LAYERS));
    o.insert("edge_keep".into(), json!(edge as u32));
    o.insert("min_similar".into(), json!(MIN_SIMILAR));
    o.insert("max_folds".into(), json!(MAX_FOLDS));
    o.insert("weigh".into(), json!("mass"));
    o.insert("heal".into(), json!({ "r": 16, "r_shared": 32, "r_experts": 8, "lr": 1e-4, "warmup": 30, "lr_floor": 0 }));
    if measure {
        o.insert("stats".into(), json!(true));
    }
    plan.insert("ergo".into(), Value::Object(o));
    // merges are blended by REAP mass, so the counting records it
    if !plan.contains_key("score") {
        plan.insert("score".into(), json!("mass"));
    }
    plan.insert("cards".into(), json!(CARDS));
    plan.insert("gpus".into(), crate::forge::tables()["rent"]["cards"][CARD]["runpod"].clone());
    // the BF16 release (2.2 TB) and a cut beside it
    plan.insert("disk_gb".into(), json!(DISK_GB));
    let name = teacher.name.to_lowercase();
    if name.contains("ergo") && !name.contains("bf16") && teacher.name.contains('/') {
        problems.push(format!("Ergo: start from {BF16_REPO}. The Forge counts, cuts, merges and heals Ergo in BF16; the MXFP4 release is for serving engines (Lamplight runs it once it is a GGUF file)."));
    }
    if measure && !rungs.is_empty() {
        problems.push("Measure the experts only: take the models to make out of the plan, or untick it. Measuring runs on the whole model and makes nothing.".into());
    }
    if truthy(plan.get("train_teacher")) {
        problems.push(format!(
            "Train the whole model first can't run on Ergo: all 256 experts take {:.0} GB in BF16, more than one machine's {CARDS} cards hold. Cut it first; the cut model's heal trains every expert it keeps.",
            params_b(EXPERTS) * 2.0
        ));
    }
    // Heal: every cut file holds the edge layers' count in every layer (spare slots masked), so that count decides the
    // fit. In BF16 when it fits; otherwise with the experts frozen in 4 bits. Models' default for those, the scale heal
    // on the squeezed file, needs Ergo files Lamplight can read (Ergo's GGUF export), which the Forge can't make yet.
    let slots = if edge > 0.0 { edge } else { EXPERTS };
    let bf16 = heal_gb(slots) <= room_gb();
    let mut new_rungs = Vec::with_capacity(rungs.len());
    let mut four = 0;
    for r in &rungs {
        let n = js::number(get(r, "keep"));
        let rname = js::string_or_empty(get(r, "name"));
        let mut r = r.clone();
        if n.is_finite() && heal4_gb(n) > room_gb() {
            problems.push(format!(
                "{rname}: keeping {} experts a layer, Ergo's heal needs about {:.0} GB even with the experts in 4 bits, more than {CARDS} cards of {} GB hold.",
                js::num_text(n),
                heal4_gb(n),
                card_gb()
            ));
        }
        if let Some(o) = r.as_object_mut() {
            if bf16 {
                o.shift_remove("experts4");
            } else {
                o.insert("experts4".into(), json!(true));
                four += 1;
            }
        }
        new_rungs.push(r);
    }
    if !rungs.is_empty() {
        plan.insert("rungs".into(), Value::Array(new_rungs));
    }
    if four > 0 {
        notes.push(format!(
            "Ergo heal: layers {} keep {} experts, which is more than a BF16 heal fits (about {}), so every expert trains through a LoRA beside it while the experts themselves stay frozen in 4 bits. The model is saved as its BF16 experts plus the LoRA. The scale heal on the squeezed file comes when Lamplight can read Ergo files.",
            WHOLE_LAYERS.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(", "),
            js::num_text(slots),
            heal_max_keep()
        ));
    }
    notes.push(format!(
        "Ergo runs on {CARDS} cards of {} GB on one machine, about ${:.0} an hour at the Lab's card price, with a {} GB drive. Every step lays the model over all of them. Unproven in our lab, as we have yet to test.",
        card_gb(),
        per_hour(),
        DISK_GB
    ));
    if measure {
        notes.push(format!(
            "Measuring: every expert's picks, REAP scores and output similarity on {CHUNKS} chunks of {CHUNK_WORDS} words ({:.0}% neutral text), sent home as counts files, with the full model's top answers kept as the heal's teacher. The Forge then cuts and merges from them.",
            GENERAL_SHARE * 100.0
        ));
    }
}

/// Whether a plan with no models to make is still a run: an Ergo measuring run is.
pub fn measures(form: &Value) -> bool {
    get(form, "ergo").and_then(|e| get(e, "measure")) == Some(&json!(true))
}

/// What the plan check and the purchase card show for an Ergo plan, or None.
pub fn check_view(plan: &Value) -> Option<Value> {
    let e = get(plan, "ergo").filter(|e| e.is_object())?;
    Some(json!({
        "cards": CARDS, "card": CARD, "perHour": js::num(per_hour()), "maxKeep": heal_max_keep(),
        "measure": get(e, "stats") == Some(&json!(true)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ergo() -> Teacher {
        Teacher { name: "Amazon-FMR/Ergo-bf16".into(), arch: "ErgoForCausalLM".into(), model_type: "ergo".into(), params_b: Some(1100.0) }
    }

    #[test]
    fn sizes_match_the_model_card() {
        // 1.1T in all, 55B picked per word (8 of 256 plus everything else)
        assert!((params_b(EXPERTS) - 1105.0).abs() < 10.0, "{}", params_b(EXPERTS));
        assert!((params_b(PICKED) - 57.0).abs() < 3.0, "{}", params_b(PICKED));
        // 8 x 141 GB (6 GB a card spare) hold a BF16 heal of a cut keeping about 100 experts (Models: about 105)
        let max = heal_max_keep();
        assert!((95..=110).contains(&max), "{max}");
        assert!(heal_gb(max as f64) <= room_gb() && heal_gb(max as f64 + 1.0) > room_gb());
        // with the experts frozen in 4 bits, even all 256 fit
        assert!(heal4_gb(EXPERTS) < room_gb(), "{}", heal4_gb(EXPERTS));
    }

    #[test]
    fn only_ergo_gets_the_fields() {
        let mut plan = Map::new();
        plan.insert("ergo".into(), json!({ "stats": true }));
        let (mut p, mut n) = (vec![], vec![]);
        to_plan(&json!({}), &Teacher { name: "Qwen/Qwen3.6-35B-A3B".into(), ..Teacher::default() }, &mut plan, &mut p, &mut n);
        assert!(plan.get("ergo").is_none() && p.is_empty() && n.is_empty());
        assert!(is_ergo(&ergo()));
        assert!(is_ergo(&Teacher { name: "Amazon-FMR/Ergo".into(), ..Teacher::default() }));
    }

    #[test]
    fn an_ergo_plan_rents_eight_cards_and_checks_each_heal() {
        let mut plan = Map::new();
        plan.insert("rungs".into(), json!([{ "name": "WickedErgo", "keep": 96 }, { "name": "Wide", "keep": 160 }]));
        let (mut p, mut n) = (vec![], vec![]);
        to_plan(&json!({}), &ergo(), &mut plan, &mut p, &mut n);
        assert_eq!(plan["cards"], json!(8));
        assert_eq!(plan["gpus"], json!(["NVIDIA H200"]));
        // Models' numbers (Bob PR 474, lab-numbers.md)
        let e = &plan["ergo"];
        assert_eq!(e["similar_words"], json!(2048));
        assert_eq!((e["chunks"].clone(), e["chunk_words"].clone(), e["general_share"].clone()), (json!(1024), json!(2048), json!(0.4)));
        assert_eq!(e["whole_layers"], json!([1, 2, 62, 63]));
        assert_eq!((e["min_similar"].clone(), e["max_folds"].clone(), e["weigh"].clone()), (json!(0.6), json!(3), json!("mass")));
        assert_eq!(e["heal"], json!({ "r": 16, "r_shared": 32, "r_experts": 8, "lr": 1e-4, "warmup": 30, "lr_floor": 0 }));
        assert_eq!(plan["score"], json!("mass"));
        assert!(e.get("stats").is_none());
        // the edge layers keep the plan's highest count (160), more than a BF16 heal fits: both heal with 4-bit experts
        assert_eq!(e["edge_keep"], json!(160));
        assert!(p.is_empty(), "{p:?}");
        assert!(plan["rungs"].as_array().unwrap().iter().all(|r| r["experts4"] == json!(true)));
        assert!(n.iter().any(|x| x.contains("frozen in 4 bits")), "{n:?}");
        // narrower cuts: the edge layers keep 96, a BF16 heal fits, no 4-bit
        let mut plan = Map::new();
        plan.insert("rungs".into(), json!([{ "name": "A", "keep": 64 }, { "name": "B", "keep": 96 }]));
        let (mut p, mut n) = (vec![], vec![]);
        to_plan(&json!({}), &ergo(), &mut plan, &mut p, &mut n);
        assert_eq!(plan["ergo"]["edge_keep"], json!(96));
        assert!(p.is_empty() && plan["rungs"].as_array().unwrap().iter().all(|r| r.get("experts4").is_none()), "{p:?} {plan:?}");
        assert!(n.iter().any(|x| x.contains("$40 an hour")), "{n:?}");
        assert_eq!(check_view(&Value::Object(plan)).unwrap()["cards"], json!(8));
    }

    #[test]
    fn measuring_needs_no_models_and_the_mxfp4_release_is_refused() {
        let mut plan = Map::new();
        plan.insert("rungs".into(), json!([]));
        let (mut p, mut n) = (vec![], vec![]);
        to_plan(&json!({ "ergo": { "measure": true } }), &Teacher { name: "Amazon-FMR/Ergo".into(), model_type: "ergo".into(), ..Teacher::default() }, &mut plan, &mut p, &mut n);
        assert_eq!(plan["ergo"]["stats"], json!(true));
        assert!(measures(&json!({ "ergo": { "measure": true } })));
        assert_eq!(p.len(), 1);
        assert!(p[0].contains(BF16_REPO));
        let mut plan = Map::new();
        plan.insert("rungs".into(), json!([{ "name": "x", "keep": 64 }]));
        plan.insert("train_teacher".into(), json!({ "experts": "lora" }));
        let mut p = vec![];
        to_plan(&json!({ "ergo": { "measure": true } }), &ergo(), &mut plan, &mut p, &mut n);
        assert_eq!(p.len(), 2, "{p:?}");
    }
}
