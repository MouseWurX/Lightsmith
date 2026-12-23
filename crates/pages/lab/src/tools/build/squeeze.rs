//! The model builder's newer cut and squeeze options (Lightsmith's own, not in Bob's page): cutting in steps, more
//! ways to squeeze at the same size, and the hand-off of a cut recipe to the Forge for a rented GPU. The brain side is
//! `crates/brain/src/lab_reap.rs`, `lab_squeeze.rs` and `lab_plans.rs`.
use super::recipe::{Cut, Recipe};
use crate::kit;
use serde_json::{json, Value};

/// The rungs before the last one, as typed ("96, 64" or "96 64"); anything that isn't a whole number is left out.
pub fn parse_steps(text: &str) -> Vec<u32> {
    text.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|w| w.trim().parse::<u32>().ok()).filter(|n| *n > 0).collect()
}

pub fn steps_text(steps: &[u32]) -> String {
    steps.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")
}

/// A first rung halfway between all the experts and the last step's count.
pub fn first_step(experts: u32, keep: u32) -> Vec<u32> {
    if experts <= keep + 1 { return vec![]; }
    vec![(experts + keep).div_ceil(2)]
}

/// The size a fitted file starts at: about the Q4_K_M size of this model.
pub fn fit_default(size_gb: f64) -> f64 {
    if size_gb > 0.0 { ((size_gb * 0.3) * 10.0).round() / 10.0 } else { 4.0 }
}

/// Methods listed so every squeeze is visible, with why each is not here yet.
pub const NOT_YET: [(&str, &str); 3] = [
    ("GPTQ rounding", "Rounds each part's numbers to cancel the error the others made, at no extra size. Needs a program the Lab doesn't have yet; the method's settings come from the Models project."),
    ("Trellis codes", "Lamplight already runs trellis-coded files; making them needs a converter the Lab doesn't have yet. The method's settings come from the Models project."),
    ("Busy and rare experts at different bits", "Keeps the busy experts sharp and squeezes the rare ones harder. Waits for Lamplight's busy/rare expert split (a draft in Lamplight, not released)."),
];

/// What the Forge needs from a cut recipe: one model per step, the last at the recipe's own count, each made from the
/// one before; the running file types the Forge makes; how the experts are judged.
pub fn forge_handoff(r: &Recipe) -> Option<Value> {
    let c: &Cut = r.smaller.cut.as_ref()?;
    let base = r.name.trim();
    let base = if base.is_empty() { "cut" } else { base };
    let word: String = base.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(16).collect();
    let mut counts: Vec<u32> = c.steps.clone();
    if c.keep > 0 { counts.push(c.keep); }
    let rungs: Vec<Value> = if c.how == "cover" && c.keep == 0 {
        vec![json!({ "name": format!("{word}-cover"), "how": "cover", "keep": 0 })]
    } else {
        counts.iter().map(|n| json!({ "name": format!("{word}-{n}x"), "how": if c.how == "cover" { "cover" } else { "number" }, "keep": n })).collect()
    };
    let quants: Vec<String> = r.smaller.files.iter().filter(|t| ["Q4_K_M", "Q3_K_M", "Q5_K_M", "Q6_K", "Q8_0"].contains(&t.as_str())).cloned().collect();
    Some(json!({ "kind": "recipe", "rungs": rungs, "quants": quants, "score": if c.how == "reap" { "reap" } else { "counts" }, "fold": c.fold }))
}

/// One line on what the Forge will be given.
pub fn forge_words(h: &Value) -> String {
    let rungs = kit::arr(h, "rungs").len();
    let score = if kit::s(h, "score") == "reap" { ", experts judged by REAP" } else { "" };
    format!("{} model{} in the Forge's plan{score}. The Forge needs the full-size weights from Hugging Face as its starting model, and nothing is rented until you press Start on its purchase card.", rungs, if rungs == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_read_as_typed() {
        assert_eq!(parse_steps("96, 64"), vec![96, 64]);
        assert_eq!(parse_steps(" 96 64,x, 0"), vec![96, 64]);
        assert_eq!(steps_text(&[96, 64]), "96, 64");
        assert_eq!(first_step(128, 64), vec![96]);
        assert_eq!(first_step(8, 7), Vec::<u32>::new());
    }

    #[test]
    fn a_cut_in_steps_goes_to_the_forge_as_rungs() {
        let mut r = Recipe::default();
        r.name = "Riker small".into();
        r.smaller.cut = Some(Cut { how: "reap".into(), keep: 64, steps: vec![96], ..Cut::cover() });
        r.smaller.files = vec!["Q4_K_M".into(), "Q2_K".into()];
        let h = forge_handoff(&r).unwrap();
        assert_eq!(h["rungs"], json!([{ "name": "Rikersmall-96x", "how": "number", "keep": 96 }, { "name": "Rikersmall-64x", "how": "number", "keep": 64 }]));
        assert_eq!(h["quants"], json!(["Q4_K_M"]));
        assert_eq!(h["score"], "reap");
        assert!(forge_words(&h).starts_with("2 models in the Forge's plan, experts judged by REAP."));
        r.smaller.cut = None;
        assert!(forge_handoff(&r).is_none());
    }
}
