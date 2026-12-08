// REAP scoring for the Lab's cut (Router-weighted Expert Activation Pruning, arXiv 2510.13999), on this computer.
//
// The lessons are read by Lamplight (Brain Engine) with the expert trace and its expert mass on (Lamplight patch 0009,
// `"expert_trace": true, "expert_trace_mass": true`). For every layer and expert the trace gives the picks over the
// request's tokens (`layers`) and the sum over those picks of the router's weight times the size (L2 norm) of what the
// expert wrote (`mass`). REAP's score is the average per pick, mass / picks: an expert that is picked rarely but
// pushes hard scores high, one that is picked often and barely changes anything scores low. The cut keeps the N
// highest-scoring experts of each layer.
//
// The same numbers and the same file shape (`experts`, `layers`, `mass`) as the Forge's pod/reap.py and pod/keep.py
// (`--by reap`) on a rented card, so a scores file made here can go to a Forge plan as it is. Bob's reap-pick.mjs
// addTrace is the reference for reading a trace. An engine without the mass patch is never quietly used for a
// "REAP" cut: the job stops and says why.

use crate::js;
use crate::lab_cut::{Counts, Signal, STOPPED};
use serde_json::{json, Value};
use std::time::Duration;

/// Running sums over the lessons read so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scores {
    pub experts: usize,
    pub used: usize,
    /// Picks per expert, per layer (None: a layer without a router).
    pub picks: Counts,
    /// Router weight x output size, summed over the picks.
    pub mass: Counts,
    pub pieces: usize,
    /// false once any trace came without mass.
    pub has_mass: bool,
}

impl Scores {
    pub fn new() -> Self {
        Scores { has_mass: true, ..Default::default() }
    }

    /// Adds one answer's expert trace. False when it isn't an expert trace with per-layer picks.
    pub fn add(&mut self, tr: &Value) -> bool {
        if !tr.is_object() || tr.get("kind").is_some_and(|k| k.as_str().is_some_and(|k| k != "experts")) {
            return false;
        }
        let Some(layers) = tr.get("layers").and_then(Value::as_array) else { return false };
        let widest = layers.iter().filter_map(Value::as_array).map(Vec::len).max().unwrap_or(0);
        let e = [tr.get("experts"), tr.get("n_expert")].into_iter().flatten().filter_map(Value::as_f64).find(|x| *x > 0.0).map(|x| x as usize).unwrap_or(if self.experts > 0 { self.experts } else { widest });
        if e == 0 {
            return false;
        }
        self.experts = e;
        if let Some(u) = tr.get("n_expert_used").and_then(Value::as_f64).filter(|u| *u > 0.0) {
            self.used = u as usize;
        }
        let mass = tr.get("mass").and_then(Value::as_array);
        if mass.is_none() {
            self.has_mass = false;
        }
        if self.picks.len() < layers.len() {
            self.picks.resize(layers.len(), None);
            self.mass.resize(layers.len(), None);
        }
        for (l, row) in layers.iter().enumerate() {
            let Some(row) = row.as_array() else { continue };
            let p = self.picks[l].get_or_insert_with(|| vec![0.0; e]);
            let m = self.mass[l].get_or_insert_with(|| vec![0.0; e]);
            let mrow = mass.and_then(|m| m.get(l)).and_then(Value::as_array);
            for x in 0..e.min(p.len()) {
                p[x] += row.get(x).and_then(Value::as_f64).unwrap_or(0.0);
                m[x] += mrow.and_then(|r| r.get(x)).and_then(Value::as_f64).unwrap_or(0.0);
            }
        }
        self.pieces += 1;
        true
    }

    /// The REAP score of every expert: mass per pick (0 for an expert never picked).
    pub fn reap(&self) -> Counts {
        self.picks
            .iter()
            .zip(&self.mass)
            .map(|(p, m)| match (p, m) {
                (Some(p), Some(m)) => Some(p.iter().zip(m).map(|(n, w)| if *n > 0.0 { w / n } else { 0.0 }).collect()),
                _ => None,
            })
            .collect()
    }

    /// The Forge's counts file shape (pod/count.py --reap, pod/keep.py reads it), plus how it was made.
    pub fn file_json(&self, brain: &str) -> Value {
        let rows = |c: &Counts| Value::Array(c.iter().map(|r| r.as_ref().map(|r| Value::Array(r.iter().map(|x| js::num(*x)).collect())).unwrap_or(Value::Null)).collect());
        json!({ "experts": self.experts, "used": self.used, "layers": rows(&self.picks), "mass": rows(&self.mass), "pieces": self.pieces, "brain": brain, "by": "Lamplight expert trace with mass (0009)" })
    }
}

/// The `keep` highest-scoring experts of each layer, in number order. Ties go to the one picked more, then the lower
/// number. A layer without a router stays None.
pub fn keep_top(score: &Counts, picks: &Counts, keep: usize) -> Vec<Option<Vec<usize>>> {
    score
        .iter()
        .enumerate()
        .map(|(l, row)| {
            row.as_ref().map(|r| {
                let p = picks.get(l).and_then(Option::as_ref);
                let mut ids: Vec<usize> = (0..r.len()).collect();
                ids.sort_by(|&a, &b| {
                    let pa = p.and_then(|p| p.get(a)).copied().unwrap_or(0.0);
                    let pb = p.and_then(|p| p.get(b)).copied().unwrap_or(0.0);
                    r[b].partial_cmp(&r[a]).unwrap_or(std::cmp::Ordering::Equal).then(pb.partial_cmp(&pa).unwrap_or(std::cmp::Ordering::Equal)).then(a.cmp(&b))
                });
                let mut top: Vec<usize> = ids.into_iter().take(keep).collect();
                top.sort();
                top
            })
        })
        .collect()
}

/// The lesson text in pieces of about `size` characters, cut at line ends, at most `most` of them.
pub fn pieces(text: &str, size: usize, most: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    for line in text.split('\n') {
        if !cur.is_empty() && cur.chars().count() + line.chars().count() > size {
            out.push(std::mem::take(&mut cur));
            if out.len() >= most {
                return out;
            }
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        // A line longer than a piece is cut at the piece size, on a character boundary.
        let mut rest = line;
        while rest.chars().count() > size {
            let cut = rest.char_indices().nth(size).map(|x| x.0).unwrap_or(rest.len());
            cur.push_str(&rest[..cut]);
            out.push(std::mem::take(&mut cur));
            if out.len() >= most {
                return out;
            }
            rest = &rest[cut..];
        }
        cur.push_str(rest);
    }
    if !cur.trim().is_empty() && out.len() < most {
        out.push(cur);
    }
    out
}

/// One piece read by the engine with the expert trace and mass: the trace, or why there is none.
fn ask(port: u16, piece: &str) -> Result<Value, String> {
    let body = json!({ "prompt": piece, "n_predict": 1, "temperature": 0, "cache_prompt": false, "stream": false, "expert_trace": true, "expert_trace_mass": true });
    // A long piece on the processor can take a while before the first byte, so the read limit is generous; it limits
    // a silence, never the whole request.
    let got = crate::lab_run::plain_request(port, "POST", "/completion", Some(&body), Duration::from_secs(30 * 60));
    let Some((status, text)) = got else {
        if crate::engine::server::health(port, Duration::from_secs(5)) == Some(200) {
            return Err("Lamplight is running but didn't answer a lesson. Try again; if it keeps happening, use fewer pieces in step 2.".into());
        }
        return Err("Lamplight stopped while it read the lessons.".into());
    };
    if !(200..300).contains(&status) {
        return Err(format!("Lamplight refused a lesson ({status}): {}", js::slice(&text, 200)));
    }
    let j: Value = serde_json::from_str(&text).map_err(|_| "Lamplight's answer wasn't JSON.".to_string())?;
    Ok(["expert_trace", "experts_trace"].iter().find_map(|k| j.get(*k).filter(|v| !v.is_null())).cloned().unwrap_or(Value::Null))
}

/// Reads every piece through the engine at `port` and adds up the scores. Stop is looked at between pieces.
pub fn score(port: u16, pieces: &[String], stop: &Signal, progress: &dyn Fn(f64)) -> Result<Scores, String> {
    score_with(port, pieces, true, stop, progress)
}

/// score, with the mass optional when only the picks are wanted (the hot-expert ranking of lab_fit.rs).
pub fn score_with(port: u16, pieces: &[String], need_mass: bool, stop: &Signal, progress: &dyn Fn(f64)) -> Result<Scores, String> {
    let mut s = Scores::new();
    for (i, p) in pieces.iter().enumerate() {
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let tr = ask(port, p)?;
        if tr.is_null() {
            return Err("Lamplight sent no expert trace, so it can't score the experts. The Lab's engine needs the expert trace; update it in Settings, Engines.".into());
        }
        if let Some(why) = tr.get("mass_why").filter(|_| need_mass).and_then(Value::as_str).filter(|_| tr.get("mass").is_some_and(Value::is_null)) {
            return Err(format!("Lamplight can't measure expert mass for this model ({why}), so a REAP cut isn't possible. Keep the busiest experts instead."));
        }
        if !s.add(&tr) {
            return Err("Lamplight's expert trace had no per-layer counts. The Lab's engine is too old for REAP; update it in Settings, Engines.".into());
        }
        if need_mass && !s.has_mass {
            return Err("Lamplight gave pick counts but no expert mass, so it can't score by REAP. Update the Lab's engine in Settings, Engines (it needs Lamplight's expert mass), or keep the busiest experts instead.".into());
        }
        progress((i + 1) as f64 / pieces.len() as f64);
    }
    if s.pieces == 0 {
        return Err("There were no lessons to score the experts on.".into());
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(layers: Value, mass: Value) -> Value {
        json!({ "kind": "experts", "experts": 4, "n_expert_used": 2, "layers": layers, "mass": mass })
    }

    #[test]
    fn traces_add_up_and_score_per_pick() {
        let mut s = Scores::new();
        assert!(s.add(&trace(json!([[4, 0, 2, 2], null]), json!([[2.0, 0.0, 3.0, 1.0], null]))));
        assert!(s.add(&trace(json!([[4, 0, 2, 2], null]), json!([[2.0, 0.0, 3.0, 1.0], null]))));
        assert_eq!(s.pieces, 2);
        assert_eq!(s.picks, vec![Some(vec![8.0, 0.0, 4.0, 4.0]), None]);
        assert_eq!(s.reap(), vec![Some(vec![0.5, 0.0, 1.5, 0.5]), None]);
        // Expert 2 pushes hardest per pick; 0 and 3 tie on score and 0 is picked more.
        assert_eq!(keep_top(&s.reap(), &s.picks, 2), vec![Some(vec![0, 2]), None]);
        let f = s.file_json("x.gguf");
        assert_eq!(f["layers"], json!([[8, 0, 4, 4], null]));
        assert_eq!(f["mass"], json!([[4, 0, 6, 2], null]));
    }

    #[test]
    fn a_trace_without_mass_is_marked() {
        let mut s = Scores::new();
        assert!(s.add(&json!({ "kind": "experts", "experts": 2, "layers": [[1, 1]] })));
        assert!(!s.has_mass);
        assert!(!s.add(&json!({ "kind": "neurons", "layers": [[1]] })));
        assert!(!s.add(&json!({ "kind": "experts", "rows": [] })));
    }

    #[test]
    fn lesson_text_in_pieces() {
        let text = "aaaa\nbbbb\ncccc\n\ndddddddddd";
        assert_eq!(pieces(text, 9, 10), vec!["aaaa\nbbbb", "cccc\n", "ddddddddd", "d"]);
        assert_eq!(pieces(text, 9, 2), vec!["aaaa\nbbbb", "cccc\n"]);
        assert_eq!(pieces("", 9, 2), Vec::<String>::new());
    }
}
