// The Lab test (lab-test.js runQuiz, lab-entry.js runEntryJob): the short quiz every Lab brain takes before it can go
// into Bob, asked of a llama-server the Lab started itself. Four parts: general knowledge, jobs done with Bob's real tool
// descriptions round a short version of his turn loop (the tools are stand-ins with fixed results; nothing on the
// computer is touched), coding, and following instructions. Scores are out of 100.
//
// The questions come from Bob's source through crates/brain/tools/lab-run-tables.mjs (data/lab-run-tables.json). A check
// written as a JavaScript pattern runs as JavaScript reads it (agent/jsre.rs); the ones written as functions are ported
// here by their place in the list.
//
// Each question is one streamed request (agent/stream.rs): a connect timeout and no limit on the whole answer; while the
// server is quiet its /health is asked, and only a server that stops answering there counts as lost. Node gives each
// question at most three minutes instead. Thinking stays off, as Node asks.

use crate::agent::guards::{bounce_text, error_hint, example_call, fix_calls};
use crate::agent::jsre;
use crate::agent::prompt::on_track_note;
use crate::agent::stream::{self, Fail, Wait};
use crate::agent::words::LAST_ROUND_NOTE;
use crate::js;
use crate::lab_cut::{Signal, STOPPED};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// data/lab-run-tables.json.
pub fn tables() -> &'static Value {
    static T: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/lab-run-tables.json")).expect("lab-run-tables.json is valid"))
}

/// stripThink: no thinking, no text before a lone closing tag, trimmed.
pub fn strip_think(t: &str) -> String {
    let a = jsre::replace(r"<think>[\s\S]*?<\/think>", "g", t, "");
    let b = jsre::replace(r"^[\s\S]*<\/think>", "", &a, "");
    js::trim(&b).to_string()
}

// ---------------------------------------------------------------- how a question is asked (lab-gen.js)

/// cleanGen: Professional mode's settings, cleaned. Thinking is asked for as it came, but every request goes out with
/// it off (Lightsmith thinks only on plan and review steps); `think` here says what the request really had.
pub fn clean_gen(g: &Value) -> Value {
    let num = |v: Option<&Value>, lo: f64, hi: f64, d: f64| {
        let n = js::number(v);
        if n.is_finite() {
            n.max(lo).min(hi)
        } else {
            d
        }
    };
    let d = &tables()["gen"];
    let ctx = js::number(js::get(g, "ctx"));
    let ctx_ok = d["ctxChoices"].as_array().is_some_and(|a| a.iter().any(|c| c.as_f64() == Some(ctx)));
    json!({
        "temperature": js::num(js::round(num(js::get(g, "temperature"), 0.0, 2.0, 0.0) * 100.0) / 100.0),
        "seed": js::num(js::round(num(js::get(g, "seed"), 0.0, 2147483647.0, js::number(d["defaults"].get("seed"))))),
        "think": false,
        "ctx": if ctx_ok { js::num(ctx) } else { d["defaults"]["ctx"].clone() },
        "repeats": js::num(js::round(num(js::get(g, "repeats"), 1.0, js::number(d.get("maxRepeats")), 1.0))),
    })
}

/// genBody: the fields of a request the settings decide (`repeat` moves the seed).
pub(crate) fn gen_body(g: &Value, max: u64, repeat: u64) -> Vec<(&'static str, Value)> {
    let x = clean_gen(g);
    vec![
        ("temperature", x["temperature"].clone()),
        ("seed", js::num(js::number(x.get("seed")) + repeat as f64)),
        ("max_tokens", json!(max)),
        ("chat_template_kwargs", json!({ "enable_thinking": false })),
    ]
}

/// How a pack or the quiz asks: the server's port, Stop, and the settings.
pub struct Asker<'a> {
    pub port: u16,
    pub stop: &'a Signal,
    pub gen: Option<&'a Value>,
    pub repeat: u64,
}

/// One answer: its words as they came, its tool calls ({ id, function: { name, arguments } }, arguments read as JSON
/// when they are, else kept as text with `raw`), and the server's speeds.
pub struct Answer {
    pub content: String,
    pub calls: Vec<Value>,
    pub tps: f64,
    pub prefill: f64,
}

impl Asker<'_> {
    /// One request: `{ messages, temperature: 0, max_tokens, chat_template_kwargs: { enable_thinking: false },
    /// ...genBody, ...tools }`, streamed.
    pub fn ask(&self, messages: &[Value], tools: Option<&Value>, max: u64) -> Result<Answer, String> {
        let mut body = Map::new();
        body.insert("messages".into(), Value::Array(messages.to_vec()));
        body.insert("temperature".into(), json!(0));
        body.insert("max_tokens".into(), json!(max));
        body.insert("chat_template_kwargs".into(), json!({ "enable_thinking": false }));
        if let Some(g) = self.gen {
            for (k, v) in gen_body(g, max, self.repeat) {
                body.insert(k.into(), v);
            }
        }
        if let Some(t) = tools.filter(|t| t.as_array().is_some_and(|a| !a.is_empty())) {
            body.insert("tools".into(), t.clone());
            body.insert("tool_choice".into(), json!("auto"));
        }
        body.insert("stream".into(), json!(true));
        let text = Value::Object(body).to_string();
        let got = stream::chat(self.port, &text, &Wait::default(), self.stop.flag(), &mut |_| {}).map_err(|f| match f {
            Fail::Stopped => STOPPED.to_string(),
            Fail::Lost(m) | Fail::Server(m) => m,
        })?;
        if self.stop.aborted() {
            return Err(STOPPED.into());
        }
        let calls = got
            .calls
            .iter()
            .map(|(id, name, args)| {
                let mut f = json!({ "name": name });
                match serde_json::from_str::<Value>(if args.is_empty() { "{}" } else { args }) {
                    Ok(v) => f["arguments"] = v,
                    Err(_) => {
                        f["arguments"] = json!(args);
                        f["raw"] = json!(args);
                    }
                }
                json!({ "id": id, "function": f })
            })
            .collect();
        let t = got.timings.unwrap_or(Value::Null);
        let speed = |k: &str| {
            let n = js::number(t.get(k));
            if n.is_nan() {
                0.0
            } else {
                n
            }
        };
        Ok(Answer { content: got.content, calls, tps: speed("predicted_per_second"), prefill: speed("prompt_per_second") })
    }

    /// lab-test.js ask: one question, its words stripped of thinking and the names of the tools it called.
    pub fn one(&self, q: &str, tools: Option<&Value>, max: u64) -> Result<(String, Vec<String>, f64, f64), String> {
        let a = self.ask(&[json!({ "role": "user", "content": q })], tools, max)?;
        let names = a.calls.iter().map(|c| js::string(c.pointer("/function/name"))).collect();
        Ok((strip_think(&a.content), names, a.tps, a.prefill))
    }
}

// ---------------------------------------------------------------- the entry test's tool jobs (lab-entry.js)

/// The stand-in tools' fixed results (lab-entry.js RESULTS).
pub fn stand_in(name: &str, a: &Value) -> String {
    let f = |k: &str| match a.get(k) {
        None => "undefined".to_string(),
        Some(v) => js::string(Some(v)),
    };
    let path_text = || match a.get("path").filter(|v| js::truthy(Some(v))) {
        Some(v) => js::string(Some(v)),
        None => String::new(),
    };
    match name {
        "web_search" => format!("1. {q} - Example Encyclopedia: {q} is about 330 m (as of 2026). https://example.org/a\n2. More on {q}: https://example.org/b", q = f("query")),
        "fetch_page" => format!("Page {}: The council approved the new bridge. Bus fares go up 5% in March. Weather: sunny.", f("url")),
        "read_file" => {
            let p = path_text().to_lowercase();
            if p.contains("missing") {
                "Error: ENOENT: no such file or directory".into()
            } else if p.contains("report") {
                "Line 1: apples 3\nLine 2: pears 4\nTotal: 9".into()
            } else {
                "To do: call the plumber\nTo do: buy milk".into()
            }
        }
        "list_folder" => "notes.txt\nreport.txt\nmissing-old.txt".into(),
        "edit_file" => {
            if js::truthy(a.get("find")) {
                format!("Changed {}.", f("path"))
            } else {
                "Error: find is missing".into()
            }
        }
        "write_file" => format!("Saved {}.", f("path")),
        "save_spreadsheet" => "Saved ledger\\releases.csv.".into(),
        "notice_board" => {
            if a.get("action") == Some(&json!("write")) {
                "Saved the board.".into()
            } else {
                "The notice board is empty.".into()
            }
        }
        "remember" => "Remembered.".into(),
        "reminders" => "Reminder set for tomorrow 09:00.".into(),
        "search_files" => "Documents\\shopping list.txt (line 1: eggs, milk, bread)".into(),
        "make_image" => "Saved the picture as pictures\\cat-in-a-hat.png.".into(),
        _ => format!("{name}: done (test stand-in)."),
    }
}

/// callsInText: <tool_call>{"name": ..., "arguments": ...}</tool_call> written in the words, for the tools given.
fn calls_in_text(text: &str, names: &[String]) -> Vec<Value> {
    let mut out = vec![];
    for m in jsre::all(r"<tool_call>\s*([\s\S]*?)\s*<\/tool_call>", "g", text) {
        let Some(Some((_, inner))) = m.get(1) else { continue };
        let Ok(o) = serde_json::from_str::<Value>(inner) else { continue };
        let Some(name) = o.get("name").filter(|n| js::truthy(Some(n))) else { continue };
        let name = js::string(Some(name));
        if !names.contains(&name) {
            continue;
        }
        let args = [o.get("arguments"), o.get("parameters")].into_iter().flatten().find(|v| !v.is_null()).cloned().unwrap_or(json!({}));
        out.push(json!({ "function": { "name": name, "arguments": args } }));
    }
    out
}

/// loop-help.js squash: lower case letters and digits only.
fn squash(k: &str) -> String {
    k.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

fn lev(a: &[char], b: &[char]) -> usize {
    let mut d: Vec<Vec<usize>> = (0..=a.len()).map(|i| vec![i; b.len() + 1]).collect();
    for (j, x) in d[0].iter_mut().enumerate() {
        *x = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
    }
    d[a.len()][b.len()]
}

/// loop-help.js nearName: the closest real tool name for one that doesn't exist.
fn near_name(name: &str, names: &[String]) -> Option<String> {
    let n = squash(name);
    if n.is_empty() {
        return None;
    }
    if let Some(x) = names.iter().find(|x| squash(x) == n) {
        return Some(x.clone());
    }
    let low = name.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit())).filter(|w| w.len() > 2).collect();
    let nc: Vec<char> = n.chars().collect();
    let (mut best, mut score) = (None, 0.0f64);
    for x in names {
        let xs: Vec<char> = squash(x).chars().collect();
        let mut s = 1.0 - lev(&nc, &xs) as f64 / nc.len().max(xs.len()) as f64;
        let xl = x.to_lowercase();
        let xw: Vec<&str> = xl.split('_').collect();
        let shared = words.iter().filter(|w| xw.iter().any(|y| y == *w || y.starts_with(*w) || w.starts_with(y))).count();
        if !words.is_empty() {
            s = s.max(shared as f64 / words.len().max(xw.len()) as f64);
        }
        if s > score {
            score = s;
            best = Some(x.clone());
        }
    }
    best.filter(|_| score >= 0.6)
}

/// TOOL_ALIASES for the entry tools: another name a brain family uses, the tool it means, and its input put in Bob's
/// shape.
fn alias(name: &str, a: &Map<String, Value>) -> Option<(&'static str, Value)> {
    let pick = |ks: &[&str]| ks.iter().find_map(|k| a.get(*k).filter(|v| !v.is_null()).cloned());
    Some(match name {
        "read_dir" | "list_directory" => ("list_folder", Value::Object(a.clone())),
        "read_text_file" => ("read_file", Value::Object(a.clone())),
        "write_to_file" => ("write_file", Value::Object(a.clone())),
        "web_fetch" => ("fetch_page", Value::Object(a.clone())),
        "grep_search" => ("search_files", Value::Object(a.clone())),
        "replace" => {
            let mut o = Map::new();
            for (k, from) in [("path", &["path", "file_path"][..]), ("find", &["find", "old_string"][..]), ("replace", &["replace", "new_string"][..])] {
                if let Some(v) = pick(from) {
                    o.insert(k.into(), v);
                }
            }
            ("edit_file", Value::Object(o))
        }
        _ => return None,
    })
}

/// loop-help.js repairJson: an object from text a brain meant as JSON, or None.
pub fn repair_json(raw: &str) -> Option<Map<String, Value>> {
    let parse = |t: &str| match serde_json::from_str::<Value>(t) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    };
    let s = js::trim(raw).to_string();
    if s.is_empty() {
        return Some(Map::new());
    }
    if let Some(o) = parse(&s) {
        return Some(o);
    }
    let mut s = jsre::replace(r"^```(?:json|javascript|js)?\s*", "i", &s, "");
    s = js::trim(&jsre::replace(r"```\s*$", "", &s, "")).to_string();
    let (a, b) = (s.find('{'), s.rfind('}'));
    match (a, b) {
        (Some(a), Some(b)) if b > a => s = s[a..=b].to_string(),
        (Some(a), _) => s = format!("{}}}", &s[a..]),
        _ => {}
    }
    if let Some(o) = parse(&s) {
        return Some(o);
    }
    let (mut out, mut in_str, mut quote, mut esc) = (String::new(), false, '"', false);
    for ch in s.chars() {
        if in_str {
            if esc {
                out.push(ch);
                esc = false;
                continue;
            }
            match ch {
                '\\' => {
                    out.push(ch);
                    esc = true;
                }
                c if c == quote => {
                    in_str = false;
                    out.push('"');
                }
                '\n' => out.push_str("\\n"),
                '\r' => {}
                '\t' => out.push_str("\\t"),
                '"' if quote == '\'' => out.push_str("\\\""),
                c => out.push(c),
            }
        } else if ch == '"' || ch == '\'' {
            in_str = true;
            quote = ch;
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    if in_str {
        out.push('"');
    }
    let mut s = jsre::replace_js(r#"([{,]\s*)([A-Za-z_][\w-]*)\s*:"#, "g", &out, "$1\"$2\":");
    s = jsre::replace(r":\s*True\b", "g", &s, ": true");
    s = jsre::replace(r":\s*False\b", "g", &s, ": false");
    s = jsre::replace(r":\s*None\b", "g", &s, ": null");
    s = jsre::replace_js(r",\s*([}\]])", "g", &s, "$1");
    let opens = s.chars().filter(|c| *c == '{' || *c == '[').count();
    let closes = s.chars().filter(|c| *c == '}' || *c == ']').count();
    if opens > closes {
        s.push_str(&"}".repeat(opens - closes));
    }
    parse(&s)
}

/// loop-help.js fixCalls for the entry test's tools: other names and near spellings first, then each call's input
/// checked and mended as Bob's loop does. Returns (bounced, mended).
fn fix_entry_calls(calls: &mut [Value], tools: &[Value], bounced_by: &mut HashMap<String, usize>) -> (usize, usize) {
    let names: Vec<String> = tools.iter().map(|t| js::string(t.pointer("/function/name"))).collect();
    let schema = |n: &str| tools.iter().find(|t| t.pointer("/function/name") == Some(&json!(n))).map(|t| t["function"].clone());
    let (mut bounced, mut mended) = (0, 0);
    for call in calls.iter_mut() {
        let name = js::trim(&js::string(call.pointer("/function/name"))).to_string();
        call["function"]["name"] = json!(name);
        let mut fixed_name = false;
        if !names.contains(&name) {
            let args = call.pointer("/function/arguments").cloned().unwrap_or(Value::Null);
            let obj = match &args {
                Value::String(s) => repair_json(s).unwrap_or_default(),
                Value::Object(o) => o.clone(),
                _ => Map::new(),
            };
            if let Some((to, a)) = alias(&name.to_lowercase(), &obj).filter(|(to, _)| names.iter().any(|n| n == to)) {
                call["function"]["name"] = json!(to);
                call["function"]["arguments"] = a;
                if let Some(f) = call["function"].as_object_mut() {
                    f.shift_remove("raw");
                }
                fixed_name = true;
            } else {
                let near = near_name(&name, &names);
                match near {
                    Some(n) if squash(&n) == squash(&name) => {
                        call["function"]["name"] = json!(n);
                        fixed_name = true;
                    }
                    _ => {
                        let shown = if name.is_empty() { "(no name)".to_string() } else { name.clone() };
                        let mean = near.map(|n| format!(" Did you mean {n}?")).unwrap_or_default();
                        call["bounce"] = json!(format!("(Not run: there's no tool called {shown}.{mean} Use one of the tools you were given.)"));
                        bounced += 1;
                        continue;
                    }
                }
            }
        }
        let tool = js::string(call.pointer("/function/name"));
        let params = schema(&tool).and_then(|s| s.get("parameters").cloned()).unwrap_or(Value::Null);
        // Words that aren't JSON: mended when they can be, else one bare value for a tool that takes one main thing.
        let mut pre_fixed = false;
        if let Some(Value::String(raw)) = call.pointer("/function/raw").cloned().or_else(|| call.pointer("/function/arguments").filter(|a| a.is_string()).cloned()) {
            match repair_json(&raw) {
                Some(o) => {
                    pre_fixed = !js::trim(&raw).is_empty() && serde_json::from_str::<Value>(&raw).is_err();
                    call["function"]["arguments"] = Value::Object(o);
                }
                None => {
                    let props = params.get("properties").and_then(Value::as_object).cloned().unwrap_or_default();
                    let required: Vec<String> = params.get("required").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|k| props.contains_key(*k)).map(str::to_string).collect()).unwrap_or_default();
                    let one = if required.len() == 1 { Some(required[0].clone()) } else if props.len() == 1 { props.keys().next().cloned() } else { None };
                    let is_text = |k: &str| {
                        let p = &props[k];
                        let t = match p.get("type") {
                            Some(Value::Array(a)) => a.iter().find(|x| *x != "null").cloned().unwrap_or(Value::Null),
                            Some(t) => t.clone(),
                            None => Value::Null,
                        };
                        t == "string" || (!js::truthy(Some(&t)) && p.get("enum").is_some_and(|e| js::truthy(Some(e))))
                    };
                    match one.filter(|k| is_text(k) && !js::trim(&raw).is_empty()) {
                        Some(k) => {
                            call["function"]["arguments"] = json!({ k: js::trim(&raw) });
                            pre_fixed = true;
                        }
                        None => {
                            let n = bounced_by.get(&tool).copied().unwrap_or(0) + 1;
                            bounced_by.insert(tool.clone(), n);
                            let example = if n >= 2 { example_call(&tool, &params) } else { String::new() };
                            call["bounce"] = json!(bounce_text(&tool, &["the input wasn't readable JSON".to_string()], &json!({}), &example));
                            call["function"]["arguments"] = json!({});
                            bounced += 1;
                            continue;
                        }
                    }
                }
            }
            if let Some(f) = call["function"].as_object_mut() {
                f.shift_remove("raw");
            }
        }
        if params.is_null() {
            if fixed_name {
                mended += 1;
            }
            continue;
        }
        let sch = |_: &str| schema(&tool);
        let one = std::slice::from_mut(call);
        // Every name here is one of the tools given, so this can't refuse.
        let _ = fix_calls(one, &sch, &[], bounced_by);
        let call = &one[0];
        if call.get("bounce").is_some() {
            bounced += 1;
        } else if call.get("fixed").is_some() || fixed_name || pre_fixed {
            mended += 1;
        }
    }
    (bounced, mended)
}

/// What one entry job did.
pub struct Job {
    pub ok: bool,
    pub ran: Vec<String>,
    pub bounced: usize,
    pub mended: usize,
    pub steps: usize,
    pub answer: String,
    pub tps: f64,
}

/// One question to the brain: the messages so far and the tools offered.
pub type Ask<'a> = &'a dyn Fn(&[Value], Option<&Value>) -> Result<Answer, String>;

/// runEntryJob: one job round the loop, up to MAX_STEPS rounds, the last with no tools so the brain answers.
pub fn run_entry_job(text: &str, need: &[String], tools: &Value, ask: Ask, stop: &Signal) -> Result<Job, String> {
    let t = tables();
    let max_steps = js::number(t["entry"].get("maxSteps")) as usize;
    let list: Vec<Value> = tools.as_array().cloned().unwrap_or_default();
    let names: Vec<String> = list.iter().map(|x| js::string(x.pointer("/function/name"))).collect();
    let mut msgs = vec![json!({ "role": "system", "content": t["entry"]["system"] }), json!({ "role": "user", "content": text })];
    let mut turn: Vec<Value> = vec![];
    let (mut ran, mut speeds): (Vec<String>, Vec<f64>) = (vec![], vec![]);
    let (mut bounced, mut mended, mut steps, mut n) = (0, 0, 0, 0);
    let mut answer = String::new();
    let mut bounced_by: HashMap<String, usize> = HashMap::new();
    for step in 0..max_steps {
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let last = step == max_steps - 1;
        let note = if last { LAST_ROUND_NOTE.replace("{{WHO}}", "the user") } else { on_track_note(text, &turn, step, Some(max_steps), "the user") };
        let mut send = msgs.clone();
        if !note.is_empty() {
            send.push(json!({ "role": "system", "content": note }));
        }
        steps += 1;
        let r = ask(&send, if last { None } else { Some(tools) })?;
        if r.tps != 0.0 {
            speeds.push(r.tps);
        }
        let mut calls = r.calls.clone();
        if calls.is_empty() && !last {
            calls = calls_in_text(&r.content, &names);
        }
        if calls.is_empty() || last {
            answer = js::trim(&jsre::replace(r"<tool_call>[\s\S]*?<\/tool_call>", "g", &strip_think(&r.content), "")).to_string();
            break;
        }
        let (b, m) = fix_entry_calls(&mut calls, &list, &mut bounced_by);
        bounced += b;
        mended += m;
        let tool_calls: Vec<Value> = calls
            .iter()
            .map(|c| {
                n += 1;
                let a = c.pointer("/function/arguments").filter(|a| js::truthy(Some(a))).cloned().unwrap_or(json!({}));
                json!({ "id": format!("call_{n}"), "type": "function", "function": { "name": c["function"]["name"], "arguments": a.to_string() } })
            })
            .collect();
        let asst = json!({ "role": "assistant", "content": strip_think(&r.content), "tool_calls": tool_calls });
        msgs.push(asst.clone());
        turn.push(asst.clone());
        for (i, c) in calls.iter().enumerate() {
            let name = js::string(c.pointer("/function/name"));
            let out = match c.get("bounce").and_then(Value::as_str).filter(|b| !b.is_empty()) {
                Some(b) => b.to_string(),
                None => {
                    ran.push(name.clone());
                    stand_in(&name, c.pointer("/function/arguments").filter(|a| js::truthy(Some(a))).unwrap_or(&json!({})))
                }
            };
            let content = format!("{out}{}", error_hint(&name, &out));
            msgs.push(json!({ "role": "tool", "tool_call_id": asst["tool_calls"][i]["id"], "content": content }));
            turn.push(json!({ "role": "tool", "tool_name": name, "content": content }));
        }
    }
    let ok = need.iter().all(|x| ran.contains(x)) && !answer.is_empty();
    let tps = if speeds.is_empty() { 0.0 } else { speeds.iter().sum::<f64>() / speeds.len() as f64 };
    Ok(Job { ok, ran, bounced, mended, steps, answer, tps })
}

// ---------------------------------------------------------------- the quiz (lab-test.js runQuiz)

/// The quiz's checks written as functions (QUIZ.following), by place.
pub(crate) fn following_ok(i: usize, t: &str) -> bool {
    match i {
        0 => jsre::replace(r#"[."']"#, "g", js::trim(t), "") == "banana",
        1 => jsre::all(r"[^\n]+", "g", js::trim(t)).iter().filter(|m| m.first().and_then(|x| x.as_ref()).is_some_and(|(_, s)| !js::trim(s).is_empty())).count() == 3,
        2 => t.contains("COLD") && t == t.to_uppercase(),
        3 => jsre::test(r"^\s*7\s*\.?\s*$", "", t),
        _ => false,
    }
}

fn pattern_ok(want: &Value, t: &str) -> bool {
    jsre::test(want["source"].as_str().unwrap_or(""), want["flags"].as_str().unwrap_or(""), t)
}

/// What runQuiz is given besides the server.
pub struct QuizOpts<'a> {
    pub on_step: &'a mut dyn FnMut(usize, usize),
    pub log: Option<&'a mut dyn FnMut(Value)>,
}

/// runQuiz: the quiz on a running server. Returns { parts: { id: { right, of, score } }, score, tps, prefillTps,
/// misses, codeChecked }. Lightsmith has no sandbox to run code a brain wrote, so the coding answers are judged by
/// their pattern, as Node judges them where its sandbox doesn't hold.
pub fn run_quiz(a: &Asker, o: QuizOpts) -> Result<Value, String> {
    let t = tables();
    let quiz = &t["quiz"];
    let ids = ["general", "tools", "coding", "following"];
    let total: usize = ids.iter().map(|k| quiz[k].as_array().map(Vec::len).unwrap_or(0)).sum();
    let (mut done, mut speeds, mut reads) = (0usize, vec![], vec![]);
    let mut parts = Map::new();
    let mut misses = vec![];
    let tools = &t["entry"]["tools"];
    let QuizOpts { on_step, mut log } = o;
    for part in ids {
        let list = quiz[part].as_array().cloned().unwrap_or_default();
        let mut right = 0;
        for (i, item) in list.iter().enumerate() {
            if a.stop.aborted() {
                return Err(STOPPED.into());
            }
            let q = js::string(item.get("q"));
            let (mut ok, mut ans) = (false, String::new());
            let tried: Result<(), String> = (|| {
                if part == "tools" {
                    let need: Vec<String> = item["need"].as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect();
                    let asker = |m: &[Value], tl: Option<&Value>| a.ask(m, tl, 700);
                    let j = run_entry_job(&q, &need, tools, &asker, a.stop)?;
                    ok = j.ok;
                    let ran = if j.ran.is_empty() { "no tool".to_string() } else { j.ran.join(", ") };
                    let b = if j.bounced > 0 { format!(", {} sent back", j.bounced) } else { String::new() };
                    let m = if j.mended > 0 { format!(", {} mended", j.mended) } else { String::new() };
                    ans = format!("(ran {ran}{b}{m}, {} steps) {}", j.steps, j.answer);
                    if j.tps != 0.0 {
                        speeds.push(j.tps);
                    }
                    return Ok(());
                }
                let (text, calls, tps, prefill) = a.one(&q, None, 400)?;
                ans = if calls.is_empty() { text.clone() } else { format!("(called {}) {text}", calls.join(", ")) };
                if tps != 0.0 {
                    speeds.push(tps);
                }
                if prefill != 0.0 {
                    reads.push(prefill);
                }
                ok = match part {
                    "following" => following_ok(i, &text),
                    _ => pattern_ok(&item["want"], &text),
                };
                Ok(())
            })();
            if let Err(e) = tried {
                if a.stop.aborted() {
                    return Err(e);
                }
            }
            if let Some(l) = log.as_mut() {
                l(json!({ "q": q, "answer": ans, "ok": ok }));
            }
            if ok {
                right += 1;
            } else {
                misses.push(json!({ "part": part, "q": q }));
            }
            done += 1;
            on_step(done, total);
        }
        let of = list.len();
        parts.insert(part.into(), json!({ "right": right, "of": of, "score": js::num(js::round(100.0 * right as f64 / of as f64)) }));
    }
    let score = js::round(parts.values().map(|p| js::number(p.get("score"))).sum::<f64>() / parts.len() as f64);
    let tps = if speeds.is_empty() { 0.0 } else { js::round(10.0 * speeds.iter().sum::<f64>() / speeds.len() as f64) / 10.0 };
    let prefill = if reads.is_empty() { 0.0 } else { js::round(reads.iter().sum::<f64>() / reads.len() as f64) };
    Ok(json!({ "parts": parts, "score": js::num(score), "tps": js::num(tps), "prefillTps": js::num(prefill), "misses": misses, "codeChecked": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_is_stripped() {
        assert_eq!(strip_think("<think>a\nb</think> Paris "), "Paris");
        assert_eq!(strip_think("left over</think>\nyes"), "yes");
    }

    #[test]
    fn the_following_checks_follow_node() {
        assert!(following_ok(0, " Banana. ".to_lowercase().as_str()));
        assert!(!following_ok(0, "Banana"));
        assert!(following_ok(1, "red\n\ngreen\nblue\n"));
        assert!(!following_ok(1, "red, green, blue"));
        assert!(following_ok(2, "COLD."));
        assert!(!following_ok(2, "Cold"));
        assert!(following_ok(3, " 7. "));
        assert!(!following_ok(3, "7 days"));
    }

    #[test]
    fn near_names_and_mended_json() {
        let names: Vec<String> = ["read_file", "web_search", "list_folder"].iter().map(|s| s.to_string()).collect();
        assert_eq!(near_name("Read_File", &names).as_deref(), Some("read_file"));
        assert_eq!(near_name("search_web", &names).as_deref(), Some("web_search"));
        assert_eq!(near_name("zzz", &names), None);
        assert_eq!(Value::Object(repair_json("```json\n{query: 'cats', n: True,}\n```").unwrap()), json!({ "query": "cats", "n": true }));
        assert_eq!(repair_json("plain words"), None);
    }

    #[test]
    fn stand_ins_answer_as_node() {
        assert_eq!(stand_in("read_file", &json!({ "path": "Missing.txt" })), "Error: ENOENT: no such file or directory");
        assert_eq!(stand_in("write_file", &json!({})), "Saved undefined.");
        assert_eq!(stand_in("other", &json!({})), "other: done (test stand-in).");
    }

    #[test]
    fn calls_written_as_text_count() {
        let names = vec!["web_search".to_string()];
        let c = calls_in_text("x <tool_call>{\"name\": \"web_search\", \"parameters\": {\"query\": \"a\"}}</tool_call> <tool_call>{\"name\":\"nope\"}</tool_call>", &names);
        assert_eq!(c, vec![json!({ "function": { "name": "web_search", "arguments": { "query": "a" } } })]);
    }

    #[test]
    fn gen_is_cleaned_and_thinking_stays_off() {
        assert_eq!(clean_gen(&json!({ "temperature": 3, "think": true, "ctx": "16384", "repeats": 9 })), json!({ "temperature": 2, "seed": 42, "think": false, "ctx": 16384, "repeats": 5 }));
        assert_eq!(clean_gen(&json!({})), json!({ "temperature": 0, "seed": 42, "think": false, "ctx": 8192, "repeats": 1 }));
    }
}
