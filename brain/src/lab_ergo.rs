// Ergo in the Forge plan (Lightsmith, 7 Dec 2026; asked by the Models project for its "Wicked Ergo" build). Amazon's Ergo
// 1.1T-A55B never fits one card, so a plan whose teacher is Ergo rents 8 of the biggest cards on one machine for every
// step, and the Forge lays the model over all of them (model-lab/forge/pod/ergo.py, run.sh). Here: finding Ergo, the
// plan's fields (plan.ergo, plan.cards, plan.gpus), whether a cut model's heal fits those cards, the measure-only run
// (per-expert picks, REAP scores and output similarity, no cut), and what the purchase card shows.
//
// Nothing here rents: the purchase card does, only when the owner presses it with the cost shown. Off by default in the
// sense that nothing changes for any other model. The sizes are worked from Ergo's config (transformers' ErgoConfig);
// the 1.2 headroom is Lightsmith's starting number, unproven in our lab, as we have yet to test.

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
/// Room over the weights for a LoRA heal (words, scores, the small new parts and their optimiser).
pub const HEADROOM: f64 = 1.2;
/// Words a layer kept for the output similarity (count.py --similar).
pub const SIMILAR_WORDS: u32 = 256;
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

fn card_gb() -> f64 {
    crate::forge::tables()["rent"]["cards"][CARD]["vastGB"].as_f64().unwrap_or(141.0)
}

/// The most experts a layer can keep and still be healed on the rented machine.
pub fn heal_max_keep() -> u32 {
    let room = CARDS as f64 * card_gb() / (2.0 * HEADROOM);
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
    let mut o = Map::new();
    o.insert("similar_words".into(), json!(SIMILAR_WORDS));
    if measure {
        o.insert("stats".into(), json!(true));
        o.insert("lessons".into(), json!(600));
    }
    plan.insert("ergo".into(), Value::Object(o));
    plan.insert("cards".into(), json!(CARDS));
    plan.insert("gpus".into(), crate::forge::tables()["rent"]["cards"][CARD]["runpod"].clone());
    // the BF16 release (2.2 TB) and a cut beside it
    plan.insert("disk_gb".into(), json!(4000));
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
    let max = heal_max_keep();
    for r in &rungs {
        let n = js::number(get(r, "keep"));
        let rname = js::string_or_empty(get(r, "name"));
        if n.is_finite() && n > max as f64 {
            problems.push(format!(
                "{rname}: keeping {} experts a layer, Ergo's heal needs about {:.0} GB, more than {CARDS} cards of {} GB hold. Keep {max} or fewer.",
                js::num_text(n),
                heal_gb(n),
                card_gb()
            ));
        } else if !n.is_finite() {
            notes.push(format!("{rname}: Ergo's heal fits {CARDS} cards of {} GB up to {max} experts a layer; a keep list with more stops before the heal.", card_gb()));
        }
    }
    notes.push(format!(
        "Ergo runs on {CARDS} cards of {} GB on one machine, about ${:.0} an hour at the Lab's card price, with a {} GB drive. Every step lays the model over all of them. Unproven in our lab, as we have yet to test.",
        card_gb(),
        per_hour(),
        4000
    ));
    if measure {
        notes.push("Measuring: every expert's picks, REAP scores and output similarity on 600 lessons, sent home as counts files. The Forge then cuts and merges from them.".into());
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
        // 8 x 141 GB hold a heal of a cut keeping about 100 experts, not the whole model
        let max = heal_max_keep();
        assert!((95..=110).contains(&max), "{max}");
        assert!(heal_gb(max as f64) <= 8.0 * 141.0 && heal_gb(max as f64 + 1.0) > 8.0 * 141.0);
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
        plan.insert("rungs".into(), json!([{ "name": "WickedErgo", "keep": 96 }, { "name": "TooBig", "keep": 160 }]));
        let (mut p, mut n) = (vec![], vec![]);
        to_plan(&json!({}), &ergo(), &mut plan, &mut p, &mut n);
        assert_eq!(plan["cards"], json!(8));
        assert_eq!(plan["gpus"], json!(["NVIDIA H200"]));
        assert_eq!(plan["ergo"]["similar_words"], json!(256));
        assert!(plan["ergo"].get("stats").is_none());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("TooBig: keeping 160 experts"), "{}", p[0]);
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
