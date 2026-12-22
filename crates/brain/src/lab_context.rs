// The Playground's long-context page, its jobs (lab-context.js planContext, startContext, forgetDemo, contextSaw and
// useContext, with the sums of public/lab-context-math.js): one long text read at each size with a note hidden in it
// and asked for at the end (and a short piece written after it, for the writing speed), the window stretched with
// YaRN when asked, and a 20-turn chat that doesn't fit a 2K window asked about its first turn. Use this in Bob writes
// Settings' per-brain size. Results in <lab>/context/<brain>.json, the newest 10.
//
// Group "lab-jobs", cut-over: a Lab job (one at a time, on the run list, stoppable). The view is lab_view.rs
// get_context. Each answer is streamed with a connect timeout (lab_play.rs chat_once), and the token counts are asked
// the same way; Node gives an answer ten minutes whole and a count 30 seconds.

use crate::agent::stream::{self, Fail, Wait};
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_jobs::slug_of;
use crate::lab_play::{chat_once, keep_record, page_log, Spec};
use crate::lab_run::{card_check, child_env, preflight, start_server, Serve};
use crate::lab_view::{context_view, lv, tool};
use crate::place::{all_ctx, CTX_CHOICES};
use crate::Brain;
use serde_json::{json, Value};
use std::path::Path;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const NEEDLES: [&str; 8] = ["lantern", "otter", "copper", "meadow", "harbour", "quartz", "juniper", "falcon"];
const DEPTHS: [f64; 3] = [0.25, 0.5, 0.75];
const FORGET_WINDOW: u64 = 2048;
const NEEDLE_Q: &str = "What is the secret word for the blue door? Answer with the word only.";
const FORGET_FACTS: [&str; 20] = [
    "my cat is called Pickle", "my bike is green", "I was born in March", "my sister lives in Leeds", "I play the cello", "my favourite soup is leek",
    "my car is a 2009 estate", "I am allergic to wasps", "my house number is 41", "I collect old maps", "my boss is called Ines", "I drink tea without sugar",
    "my garden has three apple trees", "I learned to swim at nine", "my phone is cracked", "I prefer trains to planes", "my dog is scared of hoovers", "I keep bees",
    "my desk faces a window", "I am saving for a canoe",
];
const FORGET_Q: &str = "What is my cat called? Answer in a few words.";
const FORGET_A: &str = "pickle";
const PAD: &str = "Here is some small talk to fill the chat a little, the way real chats ramble about the weather, the week and what is for dinner, before getting to the point.";

fn lengths() -> Vec<u64> {
    lv()["lengths"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
}
fn stretches() -> Vec<f64> {
    lv()["stretch"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect()
}
fn squeezes() -> Vec<Value> {
    lv()["squeeze"].as_array().cloned().unwrap_or_default()
}
/// squeezeOf: the squeeze named, or Half.
fn squeeze_of(id: Option<&Value>) -> Value {
    let all = squeezes();
    all.iter().find(|s| id.is_some_and(|i| s.get("id") == Some(i))).cloned().unwrap_or_else(|| all[1].clone())
}
fn work() -> f64 {
    js::number(lv().get("work"))
}

/// kLabel: 1K, 32K, 1M.
pub fn k_label(v: f64) -> String {
    if v >= 1048576.0 && v % 1048576.0 == 0.0 {
        format!("{}M", js::num_text(v / 1048576.0))
    } else if v >= 1024.0 {
        format!("{}K", js::num_text(js::round(v / 1024.0)))
    } else {
        js::num_text(v)
    }
}

/// ramRoom: what the system keeps for itself.
fn ram_room(ram: f64) -> f64 {
    0f64.max(ram - if ram <= 16.0 * GIB { 3.0 } else { 6.0 } * GIB)
}

/// meter's `where` at one size: 'card', 'spill' or 'no'.
fn where_at(file: f64, per_token: f64, ctx: f64, squeeze: &str, card: f64, ram: f64) -> &'static str {
    let kv = if per_token > 0.0 { per_token * ctx * js::number(squeeze_of(Some(&json!(squeeze))).get("bytes")) } else { 0.0 };
    let total = file + kv + work();
    if card != 0.0 && total <= card {
        "card"
    } else if total <= card + ram_room(ram) {
        "spill"
    } else {
        "no"
    }
}

/// fitsAnswer's numbers (fitLines): the biggest stop on the card, and the biggest that fits at all.
fn fit_lines(file: f64, per_token: f64, max: Option<f64>, squeeze: &str, card: f64, ram: f64) -> (f64, f64) {
    if per_token.is_nan() || per_token <= 0.0 {
        return (0.0, 0.0);
    }
    let stops = lv()["stops"].as_array().cloned().unwrap_or_else(|| [2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576].iter().map(|x| json!(x)).collect());
    let (mut c, mut a) = (0.0, 0.0);
    for s in stops.iter().filter_map(Value::as_f64).filter(|s| max.is_none_or(|m| m == 0.0 || *s <= m)) {
        match where_at(file, per_token, s, squeeze, card, ram) {
            "card" => {
                c = s;
                a = s;
            }
            "spill" => a = s,
            _ => {}
        }
    }
    (c, a)
}

/// ladderTexts' two parts, read as one long text.
fn source_text() -> String {
    let t = &crate::lab_quiz::tables()["ladder"]["texts"];
    format!("{}\n{}", js::string(t.get("tune")), js::string(t.get("score")))
}

/// haystack: about `tokens` tokens of Bob's own Help with the note at `depth` (counted in UTF-16 units, as Node does).
pub fn haystack(tokens: u64, needle: &str, depth: f64, source: &str) -> String {
    let src: Vec<u16> = source.encode_utf16().chain("\n".encode_utf16()).collect();
    let want = 200usize.max(js::round(tokens as f64 * 3.6) as usize);
    let mut text: Vec<u16> = Vec::with_capacity(want + src.len());
    while text.len() < want {
        text.extend_from_slice(&src);
    }
    text.truncate(want);
    let from = js::round(want as f64 * depth) as usize;
    // text.lastIndexOf('\n', from) + 1 || from
    let nl = text[..(from + 1).min(text.len())].iter().rposition(|c| *c == u16::from(b'\n'));
    let at = match nl {
        Some(i) => i + 1,
        None => from,
    }
    .min(text.len());
    let note: Vec<u16> = format!("A note for later: the secret word for the blue door is {needle}.\n").encode_utf16().collect();
    let mut out = text[..at].to_vec();
    out.extend(note);
    out.extend_from_slice(&text[at..]);
    String::from_utf16_lossy(&out)
}

/// found: the needle as a whole word.
fn found(answer: &str, needle: &str) -> bool {
    crate::agent::jsre::test(&format!(r"\b{needle}\b"), "i", answer)
}

/// forgetTurns: twenty turns, each telling the brain one small thing.
fn forget_turns(pad: &str) -> Vec<[Value; 2]> {
    FORGET_FACTS
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut you = f.to_string();
            for (from, to) in [("my ", "your "), ("I am ", "you are "), ("I was ", "you were "), ("I ", "you ")] {
                if let Some(rest) = you.strip_prefix(from) {
                    you = format!("{to}{rest}");
                }
            }
            [json!({ "role": "user", "content": format!("Turn {}. Something about me: {f}. {pad}", i + 1) }), json!({ "role": "assistant", "content": format!("Got it: {you}. I'll remember that.") })]
        })
        .collect()
}

/// keptFrom: the first turn that still fits when the newest are kept.
fn kept_from(turns: &[u64], window: u64, reserve: u64) -> usize {
    let mut used = reserve;
    for i in (0..turns.len()).rev() {
        used += turns[i];
        if used > window {
            return i + 1;
        }
    }
    0
}

/// countTokens: llama-server's own count for a piece of text (streamed with a connect timeout, not a whole limit).
fn count_tokens(port: u16, content: &str, stop: &Signal) -> Result<u64, String> {
    let mut lines = vec![];
    let (_, _) = stream::events(port, "/tokenize", &json!({ "content": content }).to_string(), &Wait::default(), stop.flag(), &mut |l| {
        lines.push(l.to_string());
        Ok(())
    })
    .map_err(|f| match f {
        Fail::Stopped => STOPPED.to_string(),
        Fail::Lost(m) | Fail::Server(m) => m,
    })?;
    let j: Value = serde_json::from_str(&lines.join("\n")).map_err(|e| e.to_string())?;
    Ok(j["tokens"].as_array().map_or(0, |a| a.len() as u64))
}

pub struct Plan {
    pub brain: Value,
    pub sizes: Vec<u64>,
    pub stretch: f64,
    pub squeeze: String,
    pub forget: bool,
    pub top: u64,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// planContext.
pub fn plan_context(b: &Brain, c: &Value) -> Plan {
    let v = context_view(b);
    let mut p = Plan { brain: Value::Null, sizes: vec![], stretch: 1.0, squeeze: "half".into(), forget: false, top: 0, problems: vec![], notes: vec![] };
    let want = js::string_or_empty(get(c, "brain"));
    let Some(br) = v["brains"].as_array().and_then(|a| a.iter().find(|x| js::string(x.get("id")) == want)).cloned() else {
        p.problems.push("Pick a brain.".into());
        return p;
    };
    let name = js::string(br.get("name"));
    let st = js::number(get(c, "stretch"));
    p.stretch = if stretches().contains(&st) { st } else { 1.0 };
    p.squeeze = js::string(squeeze_of(get(c, "squeeze")).get("id"));
    let max = js::number(br.get("max"));
    let max = if max.is_nan() || max == 0.0 { None } else { Some(max) };
    // [].concat(c.sizes || LENGTHS).map(Number)
    let asked: Vec<f64> = match get(c, "sizes").filter(|s| truthy(Some(s))) {
        Some(Value::Array(a)) => a.iter().map(|x| js::number(Some(x))).collect(),
        Some(x) => vec![js::number(Some(x))],
        None => lengths().iter().map(|n| *n as f64).collect(),
    };
    let top_ok = max.unwrap_or(32768.0) * p.stretch;
    p.sizes = lengths().into_iter().filter(|n| (*n as f64) <= top_ok && asked.contains(&(*n as f64))).collect();
    if p.sizes.is_empty() {
        p.problems.push("Tick at least one size this brain can read.".into());
    }
    if max.is_none() {
        p.notes.push(format!("Bob couldn't read the longest text {name} was made for, so the ladder stops at {} unless you stretch it.", k_label(32768.0)));
    }
    if p.stretch > 1.0 {
        p.notes.push(format!(
            "Stretched {}x: {name}'s positions are spread out so it can read up to {}. Stretching trades a little sharpness everywhere for reach; compare the needle results with a plain run.",
            js::num_text(p.stretch),
            k_label(max.unwrap_or(32768.0) * p.stretch)
        ));
    }
    p.forget = get(c, "forget") == Some(&json!(true));
    p.top = p.sizes.iter().copied().max().unwrap_or(0).max(if truthy(get(c, "forget")) { 8192 } else { 0 });
    let per = js::number(br.get("perToken"));
    let (card, all) = fit_lines(js::number(br.get("fileBytes")), per, None, &p.squeeze, js::number(v.get("cardBytes")), js::number(v.get("ramBytes")));
    let top = p.top as f64;
    if per > 0.0 && all != 0.0 && top > all {
        p.problems.push(format!("{} won't fit next to {name} on this replicant matrix (it holds about {}). Untick the biggest sizes or pick a smaller cache.", k_label(top), k_label(all)));
    } else if per > 0.0 && card != 0.0 && top > card {
        p.notes.push(format!("From {} up, part of it runs from RAM, so the speed drop you see there is the spill as well as the length.", k_label(card * 2.0)));
    }
    let t = tool(&b.cfg(), &b.machine, "llama-server");
    if !t.found {
        p.problems.push(format!("{} isn't in Bob's engine folder. Settings > Engines: the built-in engine has it.", crate::lab_run::base(&t.path)));
    }
    let minutes = 1f64.max(js::round(p.sizes.iter().map(|n| *n as f64 / 1500.0).sum::<f64>() / 60.0));
    p.notes.push(format!("About {} minute{} on a fast card; much longer if it spills into RAM.", js::num_text(minutes), if minutes == 1.0 { "" } else { "s" }));
    p.brain = br;
    p
}

/// A timing as Node's `Number(x) || 0`.
fn num0(t: &Value, k: &str) -> f64 {
    let n = js::number(t.get(k));
    if n.is_nan() {
        0.0
    } else {
        n
    }
}
/// `x || null` for a number.
fn or_null(x: f64) -> Value {
    if x == 0.0 || x.is_nan() {
        Value::Null
    } else {
        js::num(x)
    }
}

/// forgetDemo: the whole chat, then only the newest turns that fit a 2K window, each asked about the first turn.
fn forget_demo(port: u16, stop: &Signal) -> Result<Value, String> {
    let turns = forget_turns(PAD);
    let mut sizes = vec![];
    for [u, a] in &turns {
        sizes.push(count_tokens(port, &js::string(u.get("content")), stop)? + count_tokens(port, &js::string(a.get("content")), stop)? + 10);
    }
    let from = kept_from(&sizes, FORGET_WINDOW, 300);
    let ask = |from: usize| -> Result<String, String> {
        let mut msgs: Vec<Value> = turns[from..].iter().flat_map(|t| t.iter().cloned()).collect();
        msgs.push(json!({ "role": "user", "content": FORGET_Q }));
        Ok(chat_once(port, &msgs, 30, false, stop)?.text)
    };
    let all = ask(0)?;
    let kept = ask(from)?;
    let said = |t: &str| json!({ "text": js::slice(t, 160), "right": t.to_lowercase().contains(FORGET_A) });
    Ok(json!({ "window": FORGET_WINDOW, "turns": turns.len(), "keptFrom": from + 1, "totalTokens": sizes.iter().sum::<u64>(), "whole": said(&all), "windowed": said(&kept) }))
}

/// contextSaw: the line under the results.
pub fn context_saw(rec: &Value) -> String {
    let rows = rec["rows"].as_array().cloned().unwrap_or_default();
    let (Some(a), Some(z)) = (rows.first(), rows.last()) else { return String::new() };
    let s = |v: &Value, k: &str| js::string(v.get(k));
    let mut parts = vec![];
    if truthy(a.get("writeTps")) && truthy(z.get("writeTps")) && rows.len() > 1 {
        let first = if truthy(z.get("firstWordS")) { format!(", and the first word took {} s to arrive at {}", s(z, "firstWordS"), s(z, "label")) } else { String::new() };
        parts.push(format!("Writing went from {} words a second at {} to {} at {}{first}.", s(a, "writeTps"), s(a, "label"), s(z, "writeTps"), s(z, "label")));
    }
    let miss: Vec<String> = rows.iter().filter(|x| !truthy(x.get("found"))).map(|x| s(x, "label")).collect();
    parts.push(if miss.is_empty() { "It found the note at every size.".into() } else { format!("It missed the note at {}.", miss.join(", ")) });
    if js::number(rec.get("stretch")) > 1.0 {
        parts.push(format!("This run was stretched {}x; run it plain to see what stretching cost at the short sizes.", s(rec, "stretch")));
    }
    let f = &rec["forget"];
    if truthy(Some(f)) {
        let (whole, windowed) = (f["whole"]["right"] == true, f["windowed"]["right"] == true);
        parts.push(if whole && !windowed {
            format!("With the whole chat it remembered the cat; in a 2K window turns 1 to {} fell off the end and it couldn't.", js::num_text(js::number(f.get("keptFrom")) - 1.0))
        } else if windowed {
            "It still remembered the cat in the small window, so the first turn fitted this time.".into()
        } else {
            "It didn't remember the cat even with the whole chat.".into()
        });
    }
    parts.join(" ")
}

/// startContext: the ladder (and the forgetting chat) on one server, as a Lab job.
pub fn start_context(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_context(b, c);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let brain = crate::lab::lab_brains(&cfg, &b.machine).into_iter().find(|x| x.get("id") == p.brain.get("id")).ok_or("Pick a brain.")?;
    let exe = tool(&cfg, &b.machine, "llama-server").path;
    let name = js::string(p.brain.get("name"));
    let mut steps = vec![("start".to_string(), format!("Start {name}{}", if p.stretch > 1.0 { format!(", stretched {}x", js::num_text(p.stretch)) } else { String::new() }))];
    steps.extend(p.sizes.iter().map(|n| (format!("n{n}"), format!("Read {} and find the note", k_label(*n as f64)))));
    if p.forget {
        steps.push(("forget".into(), "A 20-turn chat in a 2K window".into()));
    }
    let spec = Spec::new("context", format!("How much can {name} hold?"), p.brain["id"].clone(), p.brain["name"].clone(), steps);
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "context");
        x.set("start", "running", None);
        let t = js::string(squeeze_of(Some(&json!(p.squeeze))).get("type"));
        let max = js::number(p.brain.get("max"));
        let native = if max.is_nan() || max == 0.0 { 32768.0 } else { max };
        let ctx = p.top.max(if p.forget { 8192 } else { 0 }) + 1024;
        let mut args: Vec<String> = ["-fa", "on", "-ctk", &t, "-ctv", &t].iter().map(|s| s.to_string()).collect();
        if p.stretch > 1.0 {
            args.extend(crate::engine::extras::yarn_args((native * p.stretch) as u64, native as u64));
        }
        let srv = start_server(Path::new(&exe), &js::string(brain.get("gguf")), Serve { ctx: Some(ctx), args, ..Serve::default() }, &child_env(x.b), &x.stop, &log)?;
        let src = source_text();
        let mut rows = vec![];
        let now = crate::lab_play::now();
        let mut rec = json!({
            "at": js::num(now), "when": crate::lab_play::day(now), "brain": { "id": p.brain["id"], "name": p.brain["name"], "max": p.brain["max"] },
            "stretch": js::num(p.stretch), "squeeze": p.squeeze, "where": srv.place, "rows": [], "forget": null,
        });
        x.set("start", "done", None);
        let parts = p.sizes.len() as f64 + if p.forget { 1.0 } else { 0.0 };
        for (i, n) in p.sizes.iter().enumerate() {
            let (needle, depth) = (NEEDLES[i % NEEDLES.len()], DEPTHS[i % DEPTHS.len()]);
            let id = format!("n{n}");
            x.set(&id, "running", None);
            let hay = haystack(*n, needle, depth, &src);
            let a = chat_once(srv.port, &[json!({ "role": "user", "content": format!("{hay}\n\n{NEEDLE_Q}") })], 24, true, &x.stop)?;
            x.progress((100.0 * (i as f64 + 0.6)) / parts, None);
            let w = chat_once(srv.port, &[json!({ "role": "user", "content": format!("{hay}\n\nNow write about 100 words on why rivers bend.") })], 160, true, &x.stop)?;
            let ms = num0(&a.timings, "prompt_ms");
            rows.push(json!({
                "n": n, "label": k_label(*n as f64), "tokens": or_null(num0(&a.timings, "prompt_n")),
                "firstWordS": if ms != 0.0 { js::num(js::round(ms / 100.0) / 10.0) } else { Value::Null },
                "readTps": or_null(js::round(num0(&a.timings, "prompt_per_second"))),
                "writeTps": or_null(js::round(num0(&w.timings, "predicted_per_second") * 10.0) / 10.0),
                "found": found(&a.text, needle), "depth": js::num(js::round(depth * 100.0)), "answer": js::slice(&a.text, 80),
                "past": !(max.is_nan() || max == 0.0) && (*n as f64) > max,
            }));
            x.set(&id, "done", None);
        }
        rec["rows"] = json!(rows);
        if p.forget {
            x.set("forget", "running", None);
            rec["forget"] = forget_demo(srv.port, &x.stop)?;
            x.set("forget", "done", None);
        }
        drop(srv);
        let saw = context_saw(&rec);
        rec["saw"] = json!(saw);
        keep_record(&lab_dir(&x.cfg).join("context").join(format!("{}.json", slug_of(p.brain.get("id")))), &rec, 10)?;
        Ok(json!({ "context": rec, "saw": saw }))
    })
}

/// useContext: the size picked (or the biggest that fits on the card) as Settings' size for this brain.
pub fn use_context(b: &Brain, c: &Value) -> Result<Value, String> {
    let v = context_view(b);
    let want_id = js::string_or_empty(get(c, "brain"));
    let br = v["brains"].as_array().and_then(|a| a.iter().find(|x| js::string(x.get("id")) == want_id)).cloned().ok_or("Pick a brain.")?;
    let name = js::string(br.get("name"));
    let max = js::number(br.get("max"));
    let max = if max.is_nan() || max == 0.0 { None } else { Some(max) };
    let mut want = js::number(get(c, "ctx"));
    if want.is_nan() || want == 0.0 {
        want = fit_lines(js::number(br.get("fileBytes")), js::number(br.get("perToken")), max, "half", js::number(v.get("cardBytes")), js::number(v.get("ramBytes"))).0;
    }
    let most = js::number(br.get("stretchMost"));
    let within = |x: u64| max.is_none_or(|m| x as f64 <= m);
    let choices: Vec<u64> = if br["bobStretch"] == true && most.is_finite() && most != 0.0 { all_ctx().filter(|x| within(*x) || *x as f64 <= most).collect() } else { CTX_CHOICES.into_iter().filter(|x| within(*x)).collect() };
    let pick = choices.into_iter().rfind(|x| *x as f64 <= want).ok_or_else(|| format!("{name} needs at least {} to be useful, and that doesn't fit here.", k_label(CTX_CHOICES[0] as f64)))?;
    let stretched = max.is_some_and(|m| pick as f64 > m);
    let cfg = b.cfg();
    let mut per = cfg.get("brainCtx").filter(|x| x.is_object()).cloned().unwrap_or(json!({}));
    per[js::string(br.get("id"))] = json!(pick);
    let mut patch = json!({ "brainCtxOn": true, "brainCtx": per });
    if stretched {
        patch["brainCtxStretch"] = json!(true);
    }
    crate::config::Settings::open(&b.home, &b.machine).save(&patch).map_err(|e| e.to_string())?;
    let label = k_label(pick as f64);
    Ok(json!({
        "ctx": pick, "label": label,
        "line": format!("{name} now keeps {label} in mind. It's in Settings, How Bob works, Brains, \"Context size per brain\"{}. It applies the next time it loads.", if stretched { ", and Long memory is on for it" } else { "" }),
    }))
}

/// The POST half of contextRoute: plan from anywhere; start and use from this computer only.
pub fn post(b: &Brain, what: &str, c: &Value, local: bool) -> Option<Result<Value, (u16, String)>> {
    let bad = |e: String| (400, e);
    match what {
        "plan" => {
            let x = plan_context(b, c);
            Some(Ok(json!({ "problems": x.problems, "notes": x.notes, "sizes": x.sizes })))
        }
        _ if !local => Some(Err((403, "Lab jobs can only be started on this replicant matrix itself for now.".into()))),
        "start" => Some(start_context(b, c).map_err(bad)),
        "use" => Some(use_context(b, c).map_err(bad)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sums_read_as_nodes() {
        assert_eq!([k_label(1024.0), k_label(32768.0), k_label(1048576.0), k_label(1572864.0), k_label(500.0)], ["1K", "32K", "1M", "1536K", "500"]);
        assert_eq!(kept_from(&[500, 500, 500, 500, 500], 2048, 300), 2);
        assert_eq!(kept_from(&[10, 10], 2048, 300), 0);
        let t = forget_turns("");
        assert_eq!(t[2][1]["content"], "Got it: you were born in March. I'll remember that.");
        assert_eq!(t[7][1]["content"], "Got it: you are allergic to wasps. I'll remember that.");
        assert_eq!(t[4][1]["content"], "Got it: you play the cello. I'll remember that.");
        let h = haystack(100, "otter", 0.5, "line one\nline two");
        assert_eq!(h.encode_utf16().count(), 360 + "A note for later: the secret word for the blue door is otter.\n".len());
        assert!(found("It is Otter.", "otter") && !found("otters", "otter"));
    }
}
