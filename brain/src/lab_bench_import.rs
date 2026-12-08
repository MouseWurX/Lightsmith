// The big public benchmarks as your own Benchmarks packs (Lab, Benchmarks): GPQA Diamond, Humanity's Last Exam (text
// questions), AIME 2024 and MATH-500, fetched from Hugging Face with your own HF_TOKEN (gated sets need their terms
// accepted on their pages first) or read from a file you downloaded (CSV, JSON lines or JSON). The sets are written to
// <lab>/my-packs/ on this computer only; the app never ships or uploads them (GPQA's makers ask that it is never
// reposted).
//
// Each set becomes items Benchmarks already marks: GPQA's four choices shuffled the same way every time and marked by
// letter; AIME by whole number; MATH-500 and HLE's short answers by "math" (the final answer, tidied: \boxed{},
// "Answer:", spaces, $, \left/\right, \dfrac, trailing period, and numbers compared as numbers). HLE questions with a
// picture are left out (they need a vision model).
//
// Scores from these packs are comparable only with other scores from this Lab: answers are asked with thinking off at
// temperature 0, one try each, and graded without a judge model.

use crate::js;
use crate::lab::lab_dir;
use crate::library_get::rows_of;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};

/// The sets the app knows by name: (id, title, Hugging Face dataset, config, split, kind).
pub const SETS: &[(&str, &str, &str, &str, &str, &str)] = &[
    ("gpqa-diamond", "GPQA Diamond", "Idavidrein/gpqa", "gpqa_diamond", "train", "gpqa"),
    ("hle-text", "Humanity's Last Exam (text questions)", "cais/hle", "default", "test", "hle"),
    ("aime-2024", "AIME 2024", "HuggingFaceH4/aime_2024", "default", "train", "aime"),
    ("math-500", "MATH-500", "HuggingFaceH4/MATH-500", "default", "test", "math500"),
];

/// Longest answer an imported question may take (tokens); thinking stays off.
const MAX_TOKENS: u64 = 2048;

fn text(row: &Map<String, Value>, keys: &[&str]) -> String {
    keys.iter().filter_map(|k| row.get(*k)).map(|v| match v { Value::String(s) => s.trim().to_string(), Value::Null => String::new(), o => o.to_string() }).find(|s| !s.is_empty()).unwrap_or_default()
}

/// A small fixed hash (FNV-1a), so GPQA's choices land in the same order on every computer and every run.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// One row as a Benchmarks item, or None when it can't be asked (no question or answer, or a picture).
pub fn item_of(kind: &str, row: &Map<String, Value>) -> Option<Value> {
    match kind {
        "gpqa" => {
            let q = text(row, &["Question", "question"]);
            let right = text(row, &["Correct Answer"]);
            let wrong: Vec<String> = (1..=3).map(|i| text(row, &[&format!("Incorrect Answer {i}")])).collect();
            if q.is_empty() || right.is_empty() || wrong.iter().any(String::is_empty) {
                return None;
            }
            let mut choices: Vec<(u64, String, bool)> = std::iter::once((fnv(&format!("{q}\u{0}{right}")), right.clone(), true)).chain(wrong.into_iter().map(|w| (fnv(&format!("{q}\u{0}{w}")), w, false))).collect();
            choices.sort_by_key(|c| c.0);
            let letters = ["A", "B", "C", "D"];
            let lines: Vec<String> = choices.iter().enumerate().map(|(i, c)| format!("{}) {}", letters[i], c.1)).collect();
            let a = letters[choices.iter().position(|c| c.2)?];
            Some(json!({ "q": format!("{q}\n\n{}\n\nWork it out, then end with the letter of the correct choice as \"Answer: X\".", lines.join("\n")), "check": "letter", "a": a, "max": MAX_TOKENS }))
        }
        "aime" => {
            let q = text(row, &["problem", "Problem", "question"]);
            let a = text(row, &["answer", "Answer"]);
            let n: f64 = a.trim().parse().ok()?;
            if q.is_empty() {
                return None;
            }
            Some(json!({ "q": format!("{q}\n\nThe answer is a whole number from 0 to 999. Work it out, then end with \"Answer: N\"."), "check": "number", "a": n, "max": MAX_TOKENS }))
        }
        "math500" | "hle" => {
            if kind == "hle" && !text(row, &["image"]).is_empty() {
                return None;
            }
            let q = text(row, &["problem", "question", "Question"]);
            let a = text(row, &["answer", "Answer"]);
            if q.is_empty() || a.is_empty() {
                return None;
            }
            if kind == "hle" && text(row, &["answer_type"]) == "multipleChoice" {
                return Some(json!({ "q": format!("{q}\n\nEnd with the letter of the correct choice as \"Answer: X\"."), "check": "letter", "a": a.trim().to_uppercase(), "max": MAX_TOKENS }));
            }
            Some(json!({ "q": format!("{q}\n\nWork it out, then end with the final answer alone as \"Answer: ...\"."), "check": "math", "a": a, "max": MAX_TOKENS }))
        }
        _ => None,
    }
}

/// Which kind of set a file holds, from its columns.
pub fn kind_of(row: &Map<String, Value>) -> &'static str {
    if row.contains_key("Correct Answer") && row.contains_key("Incorrect Answer 1") {
        "gpqa"
    } else if row.contains_key("answer_type") {
        "hle"
    } else if row.get("answer").and_then(|a| a.as_str().map(str::trim).map(str::to_string).or(a.as_i64().map(|n| n.to_string()))).is_some_and(|a| a.parse::<u32>().is_ok_and(|n| n < 1000)) && row.contains_key("problem") && !row.contains_key("level") {
        "aime"
    } else {
        "math500"
    }
}

/// The final answer in a reply: the last \boxed{...}, else what follows the last "Answer:", else the last line.
pub fn final_answer(t: &str) -> String {
    if let Some(p) = t.rfind("\\boxed{") {
        let rest = &t[p + 7..];
        let mut depth = 1;
        for (i, c) in rest.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return rest[..i].to_string();
                    }
                }
                _ => {}
            }
        }
    }
    let low = t.to_lowercase();
    if let Some(p) = low.rfind("answer:") {
        return t[p + 7..].lines().next().unwrap_or("").trim().to_string();
    }
    t.trim().lines().last().unwrap_or("").to_string()
}

/// An answer tidied for comparing: no $, spaces, \left \right \! \, , \dfrac and \tfrac as \frac, ^\circ and \% gone,
/// \text{...} kept as its words, a trailing period gone, lower case.
pub fn tidy(a: &str) -> String {
    let mut s = a.trim().to_string();
    if let Some(inner) = s.strip_prefix("\\boxed{").and_then(|x| x.strip_suffix('}')) {
        s = inner.to_string();
    }
    for (from, to) in [("\\left", ""), ("\\right", ""), ("\\!", ""), ("\\,", ""), ("\\;", ""), ("\\dfrac", "\\frac"), ("\\tfrac", "\\frac"), ("^\\circ", ""), ("^{\\circ}", ""), ("\\%", ""), ("%", ""), ("$", ""), ("\\displaystyle", "")] {
        s = s.replace(from, to);
    }
    while let Some(p) = s.find("\\text{") {
        let rest = &s[p + 6..];
        let Some(e) = rest.find('}') else { break };
        s = format!("{}{}{}", &s[..p], &rest[..e], &rest[e + 1..]);
    }
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    s.trim_end_matches('.').to_lowercase()
}

/// A tidied answer as a number when it is one: 12, -3.5, 1,000, \frac{a}{b}, a/b.
fn as_number(s: &str) -> Option<f64> {
    let s = s.replace(',', "");
    if let Ok(n) = s.parse::<f64>() {
        return Some(n);
    }
    if let Some(r) = s.strip_prefix("\\frac{") {
        let (a, rest) = r.split_once("}{")?;
        let b = rest.strip_suffix('}')?;
        return Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?);
    }
    let (a, b) = s.split_once('/')?;
    Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)
}

/// The "math" check: the reply's final answer matches, tidied, or as numbers.
pub fn math_ok(reply: &str, want: &str) -> bool {
    let (got, want) = (tidy(&final_answer(reply)), tidy(want));
    if got.is_empty() {
        return false;
    }
    if got == want {
        return true;
    }
    match (as_number(&got), as_number(&want)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-6 * b.abs().max(1.0),
        _ => false,
    }
}

/// Writes a pack into <lab>/my-packs/<id>.json. Returns how many questions it has and how many rows were left out.
pub fn write_pack(lab: &std::path::Path, id: &str, title: &str, what: &str, kind: &str, rows: &[Map<String, Value>]) -> Result<(usize, usize), String> {
    let items: Vec<Value> = rows.iter().filter_map(|r| item_of(kind, r)).collect();
    if items.is_empty() {
        return Err("No questions could be read from it.".into());
    }
    let left = rows.len() - items.len();
    let pack = json!({ "title": title, "what": what, "version": 1, "items": items });
    let dir = lab.join("my-packs");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{id}.json")), crate::saving::spaced(&pack, 1)).map_err(|e| e.to_string())?;
    Ok((items.len(), left))
}

/// A folder of Harbor task folders as your own pack, named after the folder unless `title` is given.
pub fn harbor_pack(lab: &std::path::Path, root: &std::path::Path, title: &str) -> Result<(String, usize), String> {
    let stem = root.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "agent-tasks".into());
    let title = if title.trim().is_empty() { stem } else { title.trim().to_string() };
    let pack = crate::lab_harbor::pack_of(root, &title, 0, 1)?;
    let id: String = title.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().split('-').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("-");
    let id = if id.is_empty() { "agent-tasks".to_string() } else { js::slice(&id, 60) };
    let count = pack["items"].as_array().map(Vec::len).unwrap_or(0);
    let dir = lab.join("my-packs");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{id}.json")), crate::saving::spaced(&pack, 1)).map_err(|e| e.to_string())?;
    Ok((id, count))
}

/// Every row of a Hugging Face dataset split, 100 at a time from its dataset viewer, with your token if you have one.
fn hf_rows(b: &Brain, dataset: &str, config: &str, split: &str) -> Result<Vec<Map<String, Value>>, String> {
    let token = crate::lab_hf::key_value(b, &b.cfg(), "HF_TOKEN");
    let headers: Vec<(String, String)> = if token.is_empty() { vec![] } else { vec![("Authorization".into(), format!("Bearer {token}"))] };
    let mut out = Vec::new();
    let enc = crate::lab_hf::encode_uri_component;
    loop {
        let url = format!("https://datasets-server.huggingface.co/rows?dataset={}&config={}&split={}&offset={}&length=100", enc(dataset), enc(config), enc(split), out.len());
        let r = b.outside.get(&url, &headers).map_err(|e| format!("Hugging Face did not answer ({e})"))?;
        if r.status == 401 || r.status == 403 || r.status == 404 {
            return Err(if token.is_empty() { format!("{dataset} is gated. Accept its terms on its Hugging Face page, put your HF_TOKEN in Settings, then try again.") } else { format!("Hugging Face says your token can't open {dataset}. Accept its terms on its page first.") });
        }
        if r.status >= 400 {
            return Err(format!("Hugging Face answered {} for {dataset}", r.status));
        }
        let v: Value = serde_json::from_str(&r.body).map_err(|_| "Hugging Face's answer wasn't JSON".to_string())?;
        let rows = rows_of("rows.json", &r.body);
        let total = v.get("num_rows_total").and_then(Value::as_u64).unwrap_or(0) as usize;
        let got = rows.len();
        out.extend(rows);
        if got == 0 || out.len() >= total || out.len() >= 20_000 {
            break;
        }
    }
    Ok(out)
}

/// POST /api/lab/benchmarks/import {set} or {path, title}: a public benchmark as your own Benchmarks pack. `set` is one
/// of SETS (fetched from Hugging Face); `path` a file on this computer (its kind found from its columns). Local only.
pub fn post_import(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only this computer can import benchmarks.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let lab = lab_dir(&b.cfg());
    let set = body.get("set").and_then(Value::as_str).unwrap_or("");
    let res = if let Some(s) = SETS.iter().find(|s| s.0 == set) {
        hf_rows(b, s.2, s.3, s.4).and_then(|rows| write_pack(&lab, s.0, s.1, &format!("{} from Hugging Face ({}). Kept on this computer only.", s.1, s.2), s.5, &rows).map(|n| (s.0.to_string(), n)))
    } else {
        let path = body.get("path").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if path.is_empty() {
            return Reply::err(400, "Pick a benchmark or a file.");
        }
        let p = std::path::Path::new(&path);
        let name = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        if p.is_dir() {
            // A folder of Harbor tasks (SWE-bench Verified, Terminal-Bench 2.0): an agent benchmark run in Docker.
            return match harbor_pack(&lab, p, body.get("title").and_then(Value::as_str).unwrap_or("")) {
                Ok((id, count)) => Reply::ok(json!({ "ok": true, "id": format!("my:{id}"), "count": count, "left": 0 })),
                Err(e) => Reply::ok(json!({ "ok": false, "problems": [e] })),
            };
        }
        match std::fs::read_to_string(p) {
            Err(e) => Err(format!("Could not read the file: {e}")),
            Ok(t) => {
                let rows = rows_of(&name, &t);
                let kind = rows.first().map(kind_of).unwrap_or("math500");
                let stem = p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "benchmark".into());
                let title = body.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).map(str::to_string).unwrap_or(stem);
                let id: String = title.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().split('-').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("-");
                let id = if id.is_empty() { "benchmark".to_string() } else { js::slice(&id, 60) };
                write_pack(&lab, &id, &title, &format!("{title}, read from {name}. Kept on this computer only."), kind, &rows).map(|n| (id, n))
            }
        }
    };
    match res {
        Ok((id, (count, left))) => Reply::ok(json!({ "ok": true, "id": format!("my:{id}"), "count": count, "left": left })),
        Err(e) => Reply::ok(json!({ "ok": false, "problems": [e] })),
    }
}

/// GET /api/lab/benchmarks/sets: the public sets the app can import by name.
pub fn get_sets(_b: &Brain, _c: &Call) -> Reply {
    let sets: Vec<Value> = SETS.iter().map(|s| json!({ "id": s.0, "title": s.1, "dataset": s.2 })).collect();
    Reply::ok(json!({ "sets": sets }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn gpqa_choices_shuffle_the_same_way_every_time() {
        let r = row(json!({ "Question": "Which is a noble gas?", "Correct Answer": "Argon", "Incorrect Answer 1": "Iron", "Incorrect Answer 2": "Sodium", "Incorrect Answer 3": "Carbon" }));
        assert_eq!(kind_of(&r), "gpqa");
        let a = item_of("gpqa", &r).unwrap();
        assert_eq!(a, item_of("gpqa", &r).unwrap());
        let q = a["q"].as_str().unwrap();
        let letter = a["a"].as_str().unwrap();
        assert!(q.contains(&format!("{letter}) Argon")), "{q}");
        assert!(q.starts_with("Which is a noble gas?\n\nA) "));
        assert_eq!(a["check"], "letter");
        assert!(item_of("gpqa", &row(json!({ "Question": "Q", "Correct Answer": "x" }))).is_none());
    }

    #[test]
    fn aime_math_and_hle_rows() {
        let aime = row(json!({ "problem": "Find n.", "answer": "204", "id": 1 }));
        assert_eq!(kind_of(&aime), "aime");
        assert_eq!(item_of("aime", &aime).unwrap()["a"], json!(204.0));
        let m = row(json!({ "problem": "Simplify.", "answer": "\\frac{1}{2}", "level": 3 }));
        assert_eq!(kind_of(&m), "math500");
        assert_eq!(item_of("math500", &m).unwrap()["check"], "math");
        let pic = row(json!({ "question": "What is shown?", "answer": "a cat", "answer_type": "exactMatch", "image": "data:image/png;base64,xx" }));
        assert_eq!(kind_of(&pic), "hle");
        assert!(item_of("hle", &pic).is_none(), "picture questions are left out");
        let mc = row(json!({ "question": "Pick. A) x B) y", "answer": "b", "answer_type": "multipleChoice", "image": "" }));
        assert_eq!(item_of("hle", &mc).unwrap()["a"], "B");
    }

    #[test]
    fn math_answers_are_tidied_and_compared() {
        assert_eq!(final_answer("so \\boxed{\\frac{1}{2}} done"), "\\frac{1}{2}");
        assert_eq!(final_answer("Work.\nAnswer: 3\\sqrt{2}\nThanks"), "3\\sqrt{2}");
        assert!(math_ok("Answer: $\\dfrac{1}{2}$.", "\\frac{1}{2}"));
        assert!(math_ok("Answer: 0.5", "\\frac{1}{2}"));
        assert!(math_ok("Answer: 1,000", "1000"));
        assert!(math_ok("The answer is \\boxed{\\left( 3, \\frac{\\pi}{2} \\right)}", "\\left( 3, \\frac{\\pi}{2} \\right)"));
        assert!(math_ok("Answer: 90^\\circ", "90"));
        assert!(math_ok("Answer: \\text{Evelyn}", "\\text{Evelyn}"));
        assert!(!math_ok("Answer: 3", "4"));
        assert!(!math_ok("", "4"));
    }

    #[test]
    fn a_pack_is_written_where_benchmarks_reads_it() {
        let d = std::env::temp_dir().join(format!("lightsmith-bench-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let rows = vec![row(json!({ "problem": "1+1?", "answer": "2" })), row(json!({ "nothing": 1 }))];
        assert_eq!(write_pack(&d, "aime-2024", "AIME 2024", "test", "aime", &rows).unwrap(), (1, 1));
        let packs = crate::lab_packs::read_my_packs(&d);
        assert_eq!(packs[0]["id"], "my:aime-2024");
        assert_eq!(packs[0]["count"], json!(1));
        assert!(write_pack(&d, "x", "X", "", "aime", &rows[1..]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_task_folder_becomes_an_agent_pack() {
        let d = std::env::temp_dir().join(format!("ls-harbor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for t in ["django__django-1", "fix-git"] {
            let t = d.join("tasks").join(t);
            std::fs::create_dir_all(t.join("tests")).unwrap();
            std::fs::write(t.join("task.toml"), "[environment]\ndocker_image = \"x\"\n").unwrap();
            std::fs::write(t.join("instruction.md"), "Fix it.").unwrap();
        }
        let lab = d.join("lab");
        let (id, n) = harbor_pack(&lab, &d.join("tasks"), "Terminal-Bench 2.0").unwrap();
        assert_eq!((id.as_str(), n), ("terminal-bench-2-0", 2));
        let mine = crate::lab_packs::read_my_packs(&lab);
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0]["harbor"], json!(d.join("tasks").to_string_lossy()));
        assert_eq!(mine[0]["minutes"], json!(16));
        assert!(harbor_pack(&lab, &d.join("lab"), "").is_err(), "a folder with no tasks is refused");
        let _ = std::fs::remove_dir_all(&d);
    }
}
