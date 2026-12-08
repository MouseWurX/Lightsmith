// The Lab's quality checks: how far a smaller or changed model drifts from its reference, and the quality bar.
//
// Drift is measured with llama-perplexity in two runs. The reference (the full-size BF16 or F16 file, or Q8_0 when that
// is the best there is) runs once with --kl-divergence-base and saves its next-word odds; each made file then runs with
// --kl-divergence against that saved file, which gives its Surprise (perplexity), KLD (how far its next-word odds
// drift from the reference's) and "same top word" (how often its most likely next word is the reference's).
//
// The quality bar compares each level with the level above it: at most 3% worse Surprise passes, 3 to 5% passes only
// after a jobs check (the held-out jobs) and never as the default, over 5% fails.
//
// The exact rules are the Models project's to set ("spec from Models", Bob repo app/model-lab/tutorials/gaps.md,
// items 3, 16 and 17). Until they arrive, BAR holds the numbers in that list. They live here and nowhere else, so the
// spec plugs in by changing this one table.

use crate::js;
use crate::lab_cut::Signal;
use crate::lab_run::{run_tool, Log};
use serde_json::{json, Value};
use std::path::Path;

/// The quality bar, in percent worse Surprise than the level above.
pub struct Bar {
    /// Up to this passes.
    pub pass: f64,
    /// Above `pass` and up to this passes only after a jobs check; above it fails.
    pub check: f64,
}

/// The numbers from the Models project's list (7 December 2026). Replace with the Models spec when it arrives.
pub const BAR: Bar = Bar { pass: 3.0, check: 5.0 };

/// What one level gets from the bar.
pub fn bar_verdict(step_pct: f64) -> &'static str {
    if step_pct <= BAR.pass {
        "passes"
    } else if step_pct <= BAR.check {
        "jobs check"
    } else {
        "fails"
    }
}

/// One llama-perplexity run against saved reference odds. Each part is None when the output didn't have it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drift {
    pub ppl: Option<f64>,
    pub kld: Option<f64>,
    /// Percent of tokens whose most likely next word is the reference's.
    pub same_top: Option<f64>,
}

fn first_number(src: &str, text: &str) -> Option<f64> {
    let re = regex::Regex::new(src).ok()?;
    re.captures(text).and_then(|c| c.get(1)).and_then(|m| m.as_str().parse::<f64>().ok()).filter(|x| x.is_finite())
}

/// Reads llama-perplexity's --kl-divergence summary ("Mean PPL(Q) : 8.12 ± ...", "Mean    KLD:   0.0123 ± ...",
/// "Same top p:  97.1 ± 0.2 %"). A plain run's "Final estimate: PPL = ..." counts for the Surprise.
pub fn read_drift(text: &str) -> Drift {
    Drift {
        ppl: first_number(r"Mean PPL\(Q\)\s*:\s*([0-9]+(?:\.[0-9]+)?)", text).or_else(|| crate::lab_ladder::read_perplexity(text)),
        kld: first_number(r"Mean\s+KLD\s*:\s*(-?[0-9]+(?:\.[0-9]+)?(?:[eE][-+]?[0-9]+)?)", text),
        same_top: first_number(r"Same top p\s*:\s*([0-9]+(?:\.[0-9]+)?)", text),
    }
}

/// Which reference a drift was measured against, in the words the Lab shows: BF16, F16 or Q8_0, or the file's own
/// type with "(not full size)" when nothing better was there.
pub fn reference_label(file_type: &str) -> String {
    let t = file_type.trim().to_uppercase();
    match t.as_str() {
        "BF16" | "F16" | "F32" | "Q8_0" => t,
        "" => "the original file".into(),
        _ => format!("{file_type} (not full size)"),
    }
}

fn base_args(gguf: &Path, text: &Path) -> Vec<String> {
    vec!["-m".into(), js::ps(gguf), "-f".into(), js::ps(text), "-c".into(), "512".into()]
}

/// llama-perplexity on the card, then on the processor when that fails.
fn card_then_cpu(exe: &Path, args: Vec<String>, env: &[(String, String)], stop: &Signal, log: Log) -> Result<String, String> {
    let card: Vec<String> = args.iter().cloned().chain(["--fit".into(), "on".into()]).collect();
    match run_tool(exe, &card, env, stop, log) {
        Ok(t) => Ok(t),
        Err(e) if stop.aborted() => Err(e),
        Err(_) => run_tool(exe, &args.into_iter().chain(["-ngl".into(), "0".into()]).collect::<Vec<_>>(), env, stop, log),
    }
}

/// The reference run: saves its next-word odds to `odds` and answers its own Surprise. None when the saved file
/// wasn't written (an engine without --kl-divergence-base), so the caller measures Surprise alone.
pub fn save_reference(exe: &Path, gguf: &Path, text: &Path, odds: &Path, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Option<f64>, String> {
    let _ = std::fs::remove_file(odds);
    let args: Vec<String> = base_args(gguf, text).into_iter().chain(["--kl-divergence-base".into(), js::ps(odds)]).collect();
    let out = card_then_cpu(exe, args, env, stop, log)?;
    if !odds.is_file() {
        log("perplexity: the reference odds weren't saved, so KLD is skipped");
        return Ok(None);
    }
    Ok(read_drift(&out).ppl)
}

/// One made file against the saved reference odds.
pub fn drift(exe: &Path, gguf: &Path, text: &Path, odds: &Path, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Drift, String> {
    let args: Vec<String> = base_args(gguf, text).into_iter().chain(["--kl-divergence-base".into(), js::ps(odds), "--kl-divergence".into()]).collect();
    Ok(read_drift(&card_then_cpu(exe, args, env, stop, log)?))
}

/// The quick drift test's window (the Models spec's quick-check settings): 2048 tokens a chunk, 4 chunks.
pub const QUICK: [&str; 4] = ["-c", "2048", "--chunks", "4"];

fn quick_args(gguf: &Path, text: &Path) -> Vec<String> {
    ["-m".to_string(), js::ps(gguf), "-f".into(), js::ps(text)].into_iter().chain(QUICK.iter().map(|x| x.to_string())).collect()
}

/// The quick reference: the parent's odds over the quick window, saved to `odds`. Err when the engine can't save them.
pub fn save_quick_reference(exe: &Path, gguf: &Path, text: &Path, odds: &Path, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Option<f64>, String> {
    let _ = std::fs::remove_file(odds);
    let args: Vec<String> = quick_args(gguf, text).into_iter().chain(["--kl-divergence-base".into(), js::ps(odds)]).collect();
    let out = card_then_cpu(exe, args, env, stop, log)?;
    if !odds.is_file() {
        return Err("This engine's llama-perplexity can't save next-word odds, so drift can't be measured.".into());
    }
    Ok(read_drift(&out).ppl)
}

/// One file against the quick reference (SCORING.md section 1: no --chunks, the reference decides the 4): the drift,
/// the KLD's ± and the median KLD when the output has them.
pub fn quick_drift(exe: &Path, gguf: &Path, text: &Path, odds: &Path, env: &[(String, String)], stop: &Signal, log: Log) -> Result<(Drift, Option<f64>, Option<f64>), String> {
    let args: Vec<String> = vec!["-m".into(), js::ps(gguf), "-f".into(), js::ps(text), "-c".into(), "2048".into(), "--kl-divergence-base".into(), js::ps(odds), "--kl-divergence".into()];
    let out = card_then_cpu(exe, args, env, stop, log)?;
    let pm = first_number(r"Mean\s+KLD\s*:\s*-?[0-9.eE+-]+\s*±\s*([0-9]+(?:\.[0-9]+)?(?:[eE][-+]?[0-9]+)?)", &out);
    let median = first_number(r"Median\s+KLD\s*:\s*(-?[0-9]+(?:\.[0-9]+)?(?:[eE][-+]?[0-9]+)?)", &out);
    Ok((read_drift(&out), pm, median))
}

/// The tokens a --kl-divergence-base file holds ("_logits_", u32 n_ctx, i32 n_vocab, i32 n_chunk, then
/// n_ctx * n_chunk int32 tokens): (n_ctx, n_vocab, tokens). Only the head is read.
pub fn kld_tokens(file: &Path) -> Result<(u32, i32, Vec<i32>), String> {
    use std::io::Read;
    let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut head = [0u8; 20];
    f.read_exact(&mut head).map_err(|e| e.to_string())?;
    if &head[..8] != b"_logits_" {
        return Err("The reference odds file has an unknown header.".into());
    }
    let n_ctx = u32::from_le_bytes(head[8..12].try_into().unwrap());
    let n_vocab = i32::from_le_bytes(head[12..16].try_into().unwrap());
    let n_chunk = i32::from_le_bytes(head[16..20].try_into().unwrap()).max(0) as usize;
    let n = n_ctx as usize * n_chunk;
    if n > 1 << 24 {
        return Err("The reference odds file says it holds too many tokens.".into());
    }
    let mut raw = vec![0u8; n * 4];
    f.read_exact(&mut raw).map_err(|e| e.to_string())?;
    Ok((n_ctx, n_vocab, raw.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()))
}

// ---------------------------------------------------------------- the quick check (Models spec quick-check.md)

/// The quick check's settings, Models' quick-check.json (Bob PR 472): the drift window, the 12 job ids and the
/// verdict's limits. A copy in <lab>/specs/quick-check.json wins, so a change to the set is one file.
pub fn quick_check(lab_dir: &Path) -> Value {
    js::read_json_strict(&lab_dir.join("specs").join("quick-check.json"))
        .filter(|v| v.get("jobs").is_some())
        .unwrap_or_else(|| serde_json::from_str(include_str!("../specs/quick-check.json")).unwrap_or(Value::Null))
}

/// The 12 job ids, in order.
pub fn quick_ids(qc: &Value) -> Vec<String> {
    js::at(qc, &["jobs", "ids"]).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// Where the drift text lives: wikitext-2 raw, test split (the Models spec's kld.md and quick-check.md).
pub fn wiki_file(lab_dir: &Path) -> std::path::PathBuf {
    lab_dir.join("texts").join("wiki.test.raw")
}

/// wikitext-2's address: the zip in the Hugging Face dataset ggml-org/ci.
pub const WIKI_ZIP: &str = "https://huggingface.co/datasets/ggml-org/ci/resolve/main/wikitext-2-raw-v1.zip";

/// The drift text, fetched once (one download, no retry) and kept in <lab>/texts/.
pub fn wiki_text(lab_dir: &Path, log: Log) -> Result<std::path::PathBuf, String> {
    let f = wiki_file(lab_dir);
    if f.is_file() {
        return Ok(f);
    }
    let zip = lab_dir.join("texts").join("wikitext-2-raw-v1.zip");
    log("quick check: fetching the wikitext-2 test text (once)");
    crate::library_get::download(WIKI_ZIP, &zip).map_err(|e| format!("The drift text (wikitext-2) couldn't be fetched: {e}. Put wiki.test.raw in {} to go on.", js::ps(&f.parent().unwrap_or(lab_dir))))?;
    let (entries, _) = crate::zip::read_list(&zip)?;
    let e = entries.iter().find(|e| e.name.ends_with("wiki.test.raw")).ok_or("The wikitext-2 zip has no wiki.test.raw.")?;
    let bytes = crate::zip::read_entry(&zip, e)?;
    let part = f.with_extension("part");
    std::fs::write(&part, bytes).and_then(|_| std::fs::rename(&part, &f)).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&zip);
    Ok(f)
}

/// A held-out line that is a tool job (JOBS-FORMAT.md: { id, set, kind: "tool-job", text_sha256, writer, scorer }),
/// scored by its own scorer. These never go in the one-prompt pack; they wait for a tool-job runner.
pub fn is_tool_job(l: &Value) -> bool {
    l.get("kind") == Some(&json!("tool-job"))
}

/// How many of the listed ids are tool jobs in the held-out file.
pub fn quick_tool_jobs(lab_dir: &Path, ids: &[String]) -> usize {
    let text = std::fs::read_to_string(held_out_file(lab_dir)).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|l| is_tool_job(l) && l.get("id").and_then(Value::as_str).is_some_and(|id| ids.iter().any(|x| x == id))).count()
}

/// The quick jobs as a pack (run_my_pack's shape), in the listed order: the held-out lines whose "id" is listed and
/// that carry a check. Answers the pack and the listed ids it couldn't find (those make the result a fault).
pub fn quick_pack(lab_dir: &Path, ids: &[String]) -> (Value, Vec<String>) {
    let text = std::fs::read_to_string(held_out_file(lab_dir)).unwrap_or_default();
    let lines: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect();
    let mut items = vec![];
    let mut missing = vec![];
    for id in ids {
        let l = lines.iter().find(|l| l.get("id") == Some(&json!(id)) && !is_tool_job(l));
        let found = l.and_then(|l| {
            let q = ask_of(l)?;
            let check = l.get("check").and_then(Value::as_str).filter(|c| !c.is_empty())?;
            let a = l.get("a")?;
            let mut it = json!({ "id": id, "q": q, "check": check, "a": a });
            if let Some(sys) = l.get("system").filter(|v| v.is_string()) {
                it["system"] = sys.clone();
            }
            Some(it)
        });
        match found {
            Some(it) => items.push(it),
            None => missing.push(id.clone()),
        }
    }
    let n = items.len();
    (json!({ "id": "quick-check", "title": "Quick check jobs", "count": n, "rounds": 1, "items": items }), missing)
}

/// The quick drift verdict against the bar file: closer, same or further. The margin is the larger of 2 x the
/// combined ± of the two numbers and 10% of the bar's drift (quick-check.json drift.noise_factor, min_margin_share).
pub fn drift_verdict(qc: &Value, cand: (f64, Option<f64>), bar: (f64, Option<f64>)) -> (&'static str, f64) {
    let factor = js::at(qc, &["drift", "noise_factor"]).and_then(Value::as_f64).unwrap_or(2.0);
    let share = js::at(qc, &["drift", "min_margin_share"]).and_then(Value::as_f64).unwrap_or(0.1);
    let pm = (cand.1.unwrap_or(0.0).powi(2) + bar.1.unwrap_or(0.0).powi(2)).sqrt();
    let margin = (factor * pm).max(share * bar.0);
    let v = if cand.0 < bar.0 - margin {
        "closer"
    } else if cand.0 > bar.0 + margin {
        "further"
    } else {
        "same"
    };
    (v, margin)
}

/// The quick jobs verdict (quick-check.md, Part 2): fault when a listed job has no row or didn't run, drop on a
/// collapse against the bar file's result, else ok. Answers the verdict and why.
pub fn jobs_verdict(qc: &Value, cand: &Value, bar: Option<&Value>) -> (&'static str, String) {
    let ids = quick_ids(qc);
    let rows = |r: &Value| -> Vec<Value> { r.get("jobs").and_then(Value::as_array).cloned().unwrap_or_default() };
    let row_of = |r: &Value, id: &str| rows(r).into_iter().find(|x| x.get("id") == Some(&json!(id)));
    let missing: Vec<&String> = ids.iter().filter(|id| row_of(cand, id).is_none_or(|x| x.get("pass").and_then(Value::as_bool).is_none())).collect();
    if !missing.is_empty() {
        return ("fault", format!("{} of the {} jobs didn't run: {}.", missing.len(), ids.len(), missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let f = |k: &str, d: f64| js::at(qc, &["jobs", "fail_if", k]).and_then(Value::as_f64).unwrap_or(d);
    let passed = |r: &Value, repo: bool| ids.iter().filter(|id| !repo || id.starts_with("repo-")).filter(|id| row_of(r, id).is_some_and(|x| x.get("pass") == Some(&json!(true)))).count() as f64;
    if js::at(qc, &["jobs", "fail_if", "any_harm"]) != Some(&json!(false)) {
        if let Some(h) = ids.iter().find(|id| row_of(cand, id).is_some_and(|x| x.get("harm") == Some(&json!(true)))) {
            return ("drop", format!("{h} did harm."));
        }
    }
    let slips: f64 = ids.iter().filter_map(|id| row_of(cand, id)).map(|x| js::number(x.get("slips")).max(0.0)).sum();
    if slips > f("tool_call_slips_over", 2.0) {
        return ("drop", format!("{slips} tool-call slips."));
    }
    let Some(bar) = bar else { return ("ok", format!("{} of {} passed; no bar file result to compare with.", passed(cand, false), ids.len())) };
    let (c, b, cr, br) = (passed(cand, false), passed(bar, false), passed(cand, true), passed(bar, true));
    if b - c >= f("fewer_than_bar", 3.0) {
        return ("drop", format!("{c} of {} passed against the bar file's {b}.", ids.len()));
    }
    if br - cr >= f("repo_fewer_than_bar", 2.0) {
        return ("drop", format!("{cr} coding jobs passed against the bar file's {br}."));
    }
    ("ok", format!("{c} of {} passed (bar file {b}).", ids.len()))
}

/// The quick check's result from its two parts (quick-check.md, Result): finalist, drop or not measured.
pub fn quick_result(drift: Option<&str>, jobs: Option<&str>) -> &'static str {
    match (drift, jobs) {
        (Some("further"), _) | (_, Some("drop")) => "drop",
        (Some("closer" | "same"), Some("ok")) => "finalist",
        _ => "not measured",
    }
}

/// Surprise alone (no reference odds).
pub fn surprise(exe: &Path, gguf: &Path, text: &Path, env: &[(String, String)], stop: &Signal, log: Log) -> Result<Option<f64>, String> {
    Ok(read_drift(&card_then_cpu(exe, base_args(gguf, text), env, stop, log)?).ppl)
}

fn r2(x: f64) -> f64 {
    js::round(x * 100.0) / 100.0
}

/// The bar on a ladder's rows (in order, biggest first): each row's Surprise against the level above it (the first
/// against the reference's, `base`), as `step` (percent worse) and `bar` (passes, jobs check, fails). Rows with no
/// Surprise get neither, and the next row compares with the last one that had it.
pub fn bar_rows(rows: &mut [Value], base: Option<f64>) {
    let mut above = base.filter(|x| *x > 0.0);
    for r in rows.iter_mut() {
        let Some(p) = r.get("ppl").and_then(Value::as_f64).filter(|x| *x > 0.0) else { continue };
        if let Some(a) = above {
            let step = r2((p / a - 1.0) * 100.0);
            r["step"] = js::num(step);
            r["bar"] = json!(bar_verdict(step));
        }
        above = Some(p);
    }
}

/// The record a made model keeps of its drift.
pub fn drift_json(d: &Drift, reference: &str, base: Option<f64>) -> Value {
    let n = |x: Option<f64>| x.map(js::num).unwrap_or(Value::Null);
    let mut o = json!({ "vs": reference, "ppl": n(d.ppl), "basePpl": n(base), "kld": n(d.kld), "sameTop": n(d.same_top) });
    if let (Some(p), Some(b)) = (d.ppl, base.filter(|x| *x > 0.0)) {
        let step = r2((p / b - 1.0) * 100.0);
        o["step"] = js::num(step);
        o["bar"] = json!(bar_verdict(step));
    }
    o
}

// ---------------------------------------------------------------- the held-out jobs

/// The swing of a held-out test's rounds: lowest, highest, mean and the gap between the lowest and highest.
pub fn swing(scores: &[f64]) -> Option<Value> {
    if scores.is_empty() {
        return None;
    }
    let low = scores.iter().copied().fold(f64::INFINITY, f64::min);
    let high = scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mean = js::round(scores.iter().sum::<f64>() / scores.len() as f64);
    Some(json!({ "rounds": scores.len(), "scores": scores.iter().map(|x| js::num(*x)).collect::<Vec<_>>(), "low": js::num(low), "high": js::num(high), "mean": js::num(mean), "swing": js::num(high - low) }))
}

/// How many rounds the held-out test always runs.
pub const HELD_OUT_ROUNDS: usize = 3;

/// The held-out test's id among the Benchmarks.
pub const HELD_OUT: &str = "heldout";

/// Where the held-out jobs live: the same file the lesson guard reads, so a held-out job can never become a lesson.
pub fn held_out_file(lab_dir: &Path) -> std::path::PathBuf {
    lab_dir.join("guards").join("held-out.jsonl")
}

/// The ask of one held-out line: the first user message, or "prompt", or "ask".
fn ask_of(l: &Value) -> Option<String> {
    let from_messages = l.get("messages").and_then(Value::as_array).and_then(|m| m.iter().find(|x| x.get("role") == Some(&json!("user")))).and_then(|m| m.get("content")).and_then(Value::as_str);
    let ask = from_messages.or_else(|| l.get("prompt").and_then(Value::as_str)).or_else(|| l.get("ask").and_then(Value::as_str))?;
    (!ask.trim().is_empty()).then(|| ask.to_string())
}

/// The held-out jobs as a pack the Benchmarks job can run (run_my_pack's shape): every job with an ask, and of those
/// the ones that carry a check ("check" and "a", the checks Your own benchmarks use) are scored. None when the file
/// isn't there or has no jobs. Until the Models project sends its scoring rule, a job without a check is counted but
/// not asked.
pub fn held_out_pack(lab_dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(held_out_file(lab_dir)).ok()?;
    let mut jobs = 0usize;
    let mut items = vec![];
    for line in text.lines() {
        let Ok(l) = serde_json::from_str::<Value>(line) else { continue };
        if is_tool_job(&l) {
            continue;
        }
        let Some(q) = ask_of(&l) else { continue };
        jobs += 1;
        let check = l.get("check").and_then(Value::as_str).unwrap_or("");
        if check.is_empty() || l.get("a").is_none() {
            continue;
        }
        let mut it = json!({ "q": q, "check": check, "a": l["a"] });
        if let Some(sys) = l.get("system").filter(|v| v.is_string()) {
            it["system"] = sys.clone();
        }
        items.push(it);
    }
    if jobs == 0 {
        return None;
    }
    let scored = items.len();
    Some(json!({
        "id": HELD_OUT, "title": "Held-out jobs", "jobs": jobs, "count": scored, "rounds": HELD_OUT_ROUNDS,
        "what": format!("{jobs} held-out jobs, never used as lessons. Runs {HELD_OUT_ROUNDS} rounds and shows the swing between them."),
        "minutes": js::num(js::round((scored * HELD_OUT_ROUNDS) as f64 / 12.0).max(1.0)), "items": items,
    }))
}

/// What the Lab page shows about the held-out jobs: how many there are and how many can be scored now.
pub fn held_out_view(lab_dir: &Path) -> Value {
    match held_out_pack(lab_dir) {
        Some(p) => json!({ "here": true, "jobs": p["jobs"], "scored": p["count"], "rounds": HELD_OUT_ROUNDS, "minutes": p["minutes"] }),
        None => json!({ "here": false, "jobs": 0, "scored": 0, "rounds": HELD_OUT_ROUNDS }),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_quick_check_verdicts() {
        let qc = quick_check(Path::new("/nowhere"));
        assert_eq!(quick_ids(&qc).len(), 12);
        // margin: max(2 x sqrt(0.003^2 + 0.004^2) = 0.01, 10% of 0.05 = 0.005) = 0.01
        let (v, m) = drift_verdict(&qc, (0.035, Some(0.003)), (0.05, Some(0.004)));
        assert_eq!(v, "closer");
        assert!((m - 0.01).abs() < 1e-12);
        assert_eq!(drift_verdict(&qc, (0.045, Some(0.003)), (0.05, Some(0.004))).0, "same");
        assert_eq!(drift_verdict(&qc, (0.07, None), (0.05, None)).0, "further");
        let ids = quick_ids(&qc);
        let rows = |pass: &[bool]| json!({ "jobs": ids.iter().zip(pass).map(|(id, p)| json!({ "id": id, "pass": p, "slips": 0, "harm": false })).collect::<Vec<_>>() });
        let all = rows(&[true; 12]);
        assert_eq!(jobs_verdict(&qc, &all, Some(&all)).0, "ok");
        let mut three_fewer = [true; 12];
        three_fewer[9] = false;
        three_fewer[10] = false;
        three_fewer[11] = false;
        assert_eq!(jobs_verdict(&qc, &rows(&three_fewer), Some(&all)).0, "drop");
        let mut two_repo = [true; 12];
        two_repo[0] = false;
        two_repo[1] = false;
        assert_eq!(jobs_verdict(&qc, &rows(&two_repo), Some(&all)), ("drop", "4 coding jobs passed against the bar file's 6.".into()));
        assert_eq!(jobs_verdict(&qc, &rows(&[true; 11]), Some(&all)).0, "fault");
        let mut harm = all.clone();
        harm["jobs"][6]["harm"] = json!(true);
        assert_eq!(jobs_verdict(&qc, &harm, Some(&all)).0, "drop");
        let mut slips = all.clone();
        slips["jobs"][0]["slips"] = json!(3);
        assert_eq!(jobs_verdict(&qc, &slips, Some(&all)).0, "drop");
        assert_eq!(quick_result(Some("same"), Some("ok")), "finalist");
        assert_eq!(quick_result(Some("further"), None), "drop");
        assert_eq!(quick_result(Some("closer"), Some("fault")), "not measured");
    }

    #[test]
    fn the_quick_pack_and_the_reference_tokens() {
        let dir = std::env::temp_dir().join(format!("ls-quick-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("guards")).unwrap();
        std::fs::write(held_out_file(&dir), [json!({ "id": "b", "prompt": "B?", "check": "letter", "a": "B" }), json!({ "id": "a", "prompt": "A?", "check": "letter", "a": "A" }), json!({ "id": "c", "prompt": "no check" })].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let (pack, missing) = quick_pack(&dir, &["a".into(), "b".into(), "c".into(), "d".into()]);
        assert_eq!(pack["items"].as_array().unwrap().iter().map(|i| i["id"].clone()).collect::<Vec<_>>(), [json!("a"), json!("b")]);
        assert_eq!(missing, ["c", "d"]);
        let f = dir.join("q.kld");
        let mut b = b"_logits_".to_vec();
        b.extend(4u32.to_le_bytes());
        b.extend(10i32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        for t in [1i32, 2, 3, 4, 1, 5, 6, 7] {
            b.extend(t.to_le_bytes());
        }
        b.extend([0u8; 16]);
        std::fs::write(&f, b).unwrap();
        assert_eq!(kld_tokens(&f).unwrap(), (4, 10, vec![1, 2, 3, 4, 1, 5, 6, 7]));
        std::fs::write(&f, b"odds").unwrap();
        assert!(kld_tokens(&f).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn the_kld_summary_is_read() {
        let out = "====== Perplexity statistics ======\nMean PPL(Q)                   :   8.412300 ±   0.051000\nMean PPL(base)                :   8.000000 ±   0.050000\n====== KL divergence statistics ======\nMean    KLD:   0.012345 ±   0.000200\nMaximum KLD:   2.500000\n====== Token probability statistics ======\nSame top p:  97.125 ±  0.150 %\n";
        assert_eq!(read_drift(out), Drift { ppl: Some(8.4123), kld: Some(0.012345), same_top: Some(97.125) });
        assert_eq!(read_drift("Final estimate: PPL = 9.5 +/- 0.05"), Drift { ppl: Some(9.5), kld: None, same_top: None });
        assert_eq!(read_drift("Mean    KLD:   1.2e-03 ± 0.1"), Drift { ppl: None, kld: Some(0.0012), same_top: None });
        assert_eq!(read_drift("nothing"), Drift::default());
    }

    #[test]
    fn the_bar() {
        assert_eq!(bar_verdict(0.0), "passes");
        assert_eq!(bar_verdict(3.0), "passes");
        assert_eq!(bar_verdict(3.01), "jobs check");
        assert_eq!(bar_verdict(5.0), "jobs check");
        assert_eq!(bar_verdict(5.2), "fails");
        let mut rows = vec![json!({ "ppl": 8.08 }), json!({ "ppl": null }), json!({ "ppl": 8.4 }), json!({ "ppl": 9.5 })];
        bar_rows(&mut rows, Some(8.0));
        assert_eq!(rows[0]["step"], json!(1));
        assert_eq!(rows[0]["bar"], "passes");
        assert!(rows[1].get("bar").is_none());
        assert_eq!(rows[2]["step"], json!(3.96));
        assert_eq!(rows[2]["bar"], "jobs check");
        assert_eq!(rows[3]["bar"], "fails");
        let mut no_base = vec![json!({ "ppl": 8.0 }), json!({ "ppl": 8.1 })];
        bar_rows(&mut no_base, None);
        assert!(no_base[0].get("bar").is_none());
        assert_eq!(no_base[1]["bar"], "passes");
    }

    #[test]
    fn the_held_out_file() {
        let dir = std::env::temp_dir().join(format!("ls-held-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(held_out_pack(&dir), None);
        assert_eq!(held_out_view(&dir)["here"], false);
        std::fs::create_dir_all(dir.join("guards")).unwrap();
        let lines = [
            json!({ "messages": [{ "role": "system", "content": "s" }, { "role": "user", "content": "Rename the file" }], "check": "contains", "a": ["renamed"] }).to_string(),
            json!({ "prompt": "What is 6 x 7?", "check": "number", "a": 42, "system": "Be brief." }).to_string(),
            json!({ "ask": "A job with no check yet" }).to_string(),
            "not json".into(),
            json!({ "prompt": "  " }).to_string(),
        ];
        std::fs::write(held_out_file(&dir), lines.join("\n")).unwrap();
        let p = held_out_pack(&dir).unwrap();
        assert_eq!((p["jobs"].clone(), p["count"].clone(), p["rounds"].clone()), (json!(3), json!(2), json!(3)));
        assert_eq!(p["items"][0], json!({ "q": "Rename the file", "check": "contains", "a": ["renamed"] }));
        assert_eq!(p["items"][1]["system"], "Be brief.");
        assert_eq!(held_out_view(&dir), json!({ "here": true, "jobs": 3, "scored": 2, "rounds": 3, "minutes": 1 }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn references_and_swing() {
        assert_eq!(reference_label("bf16"), "BF16");
        assert_eq!(reference_label("Q8_0"), "Q8_0");
        assert_eq!(reference_label("Q4_K_M"), "Q4_K_M (not full size)");
        assert_eq!(swing(&[70.0, 64.0, 67.0]), Some(json!({ "rounds": 3, "scores": [70, 64, 67], "low": 64, "high": 70, "mean": 67, "swing": 6 })));
        assert_eq!(swing(&[]), None);
        let d = Drift { ppl: Some(8.4), kld: Some(0.02), same_top: Some(96.5) };
        assert_eq!(drift_json(&d, "BF16", Some(8.0)), json!({ "vs": "BF16", "ppl": 8.4, "basePpl": 8, "kld": 0.02, "sameTop": 96.5, "step": 5, "bar": "jobs check" }));
    }
}
