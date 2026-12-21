//! lightsmith-sc-peek: what Star Citizen's telemetry sends in each situation, for checking TACCO against a new patch.
//!
//! Usage: lightsmith-sc-peek [GAME_DIR] [OUT_FILE]
//! It finds the game's telemetry server in Game.log, reads the stream, and walks you through a list of situations
//! (press Enter to move to the next). For each it writes which fields arrived (field-number paths, wire type, count,
//! and the range of numbers) and what TACCO reads from them. Text values are never written, only their lengths, so
//! names stay out of the file. The passphrase comes from SC_TELEMETRY_PASSPHRASE, else from user.cfg beside
//! Game.log. Nothing is sent anywhere; the file stays where you put it.
use lightsmith_page_plugins::views::copilot::feed::Telemetry;
use lightsmith_page_plugins::views::copilot::live::{client, decode, discover, pb};
use lightsmith_page_plugins::views::copilot::user_cfg;
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const STEPS: &[&str] = &[
    "on foot in a hangar",
    "on foot inside a ship",
    "in the pilot seat",
    "in a turret seat",
    "with a target selected",
    "EVA",
    "on foot outside",
];

#[derive(Default)]
struct Seen { wire: &'static str, count: u64, min: f64, max: f64, len_max: usize }

#[derive(Default)]
struct Step { messages: u64, fields: BTreeMap<String, Seen>, tacco: Vec<String> }

fn note(map: &mut BTreeMap<String, Seen>, path: String, wire: &'static str, num: Option<f64>, len: usize) {
    let s = map.entry(path).or_insert_with(|| Seen { wire, min: f64::INFINITY, max: f64::NEG_INFINITY, ..Default::default() });
    s.count += 1;
    if let Some(n) = num.filter(|n| n.is_finite()) { s.min = s.min.min(n); s.max = s.max.max(n); }
    s.len_max = s.len_max.max(len);
}

/// Walks a message; a length-delimited field that reads cleanly as a message is walked too (depth 6 at most).
fn walk(buf: &[u8], prefix: &str, depth: u32, map: &mut BTreeMap<String, Seen>) {
    for (n, v) in pb::fields(buf) {
        let path = if prefix.is_empty() { n.to_string() } else { format!("{prefix}.{n}") };
        match v {
            pb::Val::Varint(x) => note(map, path, "varint", Some(x as f64), 0),
            pb::Val::Fixed32(x) => note(map, path, "fixed32 (float)", Some(f32::from_bits(x) as f64), 0),
            pb::Val::Fixed64(x) => note(map, path, "fixed64 (double)", Some(f64::from_bits(x)), 0),
            pb::Val::Bytes(b) => {
                if depth < 6 && is_message(b) {
                    note(map, path.clone(), "message", None, b.len());
                    walk(b, &path, depth + 1, map);
                } else {
                    let wire = if std::str::from_utf8(b).is_ok() { "text (not written)" } else { "bytes" };
                    note(map, path, wire, None, b.len());
                }
            }
        }
    }
}

fn is_message(b: &[u8]) -> bool {
    if b.is_empty() { return false; }
    let mut f = pb::fields(b);
    let mut any = false;
    for (n, _) in f.by_ref() { if n == 0 || n > 10_000 { return false; } any = true; }
    any && !f.broken
}

/// TACCO's reading in short, without the ship name.
fn tacco(t: &Telemetry) -> String {
    let mut t = t.clone();
    if t.ship.is_some() { t.ship = Some("(set)".into()); }
    format!("{t:?}").replace("Telemetry ", "")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let game = PathBuf::from(args.first().cloned().unwrap_or_else(|| discover::DEFAULT_GAME_DIR.to_string()));
    let out = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| "sc-peek.txt".into()));
    let (addr, log) = match discover::find(&game) {
        Ok(x) => x,
        Err(e) => { eprintln!("{e}"); std::process::exit(2); }
    };
    let pass = std::env::var("SC_TELEMETRY_PASSPHRASE").ok().filter(|p| !p.trim().is_empty()).or_else(|| user_cfg::passphrase_beside(&log));
    println!("Telemetry at {addr}. Passphrase: {}.", if pass.is_some() { "found" } else { "none found (set SC_TELEMETRY_PASSPHRASE)" });

    let steps: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(STEPS.iter().map(|_| Step::default()).collect()));
    let at = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let problem: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let reader = {
        let (steps, at, stop, problem) = (steps.clone(), at.clone(), stop.clone(), problem.clone());
        std::thread::spawn(move || {
            let names = decode::Names::from_data(&serde_json::Value::Null);
            let mut state = Telemetry::default();
            let mut last = String::new();
            let r = client::stream(&addr, pass.as_deref(), &stop, &mut || println!("Connected."), &mut |msg| {
                let i = at.load(Ordering::Relaxed).min(STEPS.len() - 1);
                let mut s = steps.lock().unwrap();
                let st = &mut s[i];
                st.messages += 1;
                walk(msg, "", 0, &mut st.fields);
                if let Ok(f) = decode::frame(msg, &names) { state.merge(&f); }
                let now = tacco(&state);
                if now != last && st.tacco.len() < 40 { st.tacco.push(now.clone()); last = now; }
                !stop.load(Ordering::Relaxed)
            });
            match r {
                Ok(e) => println!("Stream ended: {e:?}"),
                Err(e) => { println!("Stream problem: {e}"); *problem.lock().unwrap() = Some(e); }
            }
        })
    };

    let stdin = std::io::stdin();
    for (i, s) in STEPS.iter().enumerate() {
        at.store(i, Ordering::Relaxed);
        println!("\nStep {} of {}: {s}. Stay there about 20 seconds, then press Enter.", i + 1, STEPS.len());
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 { break; }
        let n = steps.lock().unwrap()[i].messages;
        println!("  {n} messages for this step.");
    }
    stop.store(true, Ordering::Relaxed);
    std::thread::sleep(std::time::Duration::from_secs(2));
    drop(reader);

    let mut f = std::fs::File::create(&out).expect("can't write the output file");
    let _ = writeln!(f, "lightsmith-sc-peek. Field paths are protobuf field numbers from the top of each stream message.");
    if let Some(p) = problem.lock().unwrap().as_ref() { let _ = writeln!(f, "Stream problem: {p}"); }
    let s = steps.lock().unwrap();
    for (i, st) in s.iter().enumerate() {
        let _ = writeln!(f, "\n== {}: {} ({} messages)", i + 1, STEPS[i], st.messages);
        for (p, v) in &st.fields {
            let range = if v.min.is_finite() { format!(" {} .. {}", v.min, v.max) } else { String::new() };
            let len = if v.len_max > 0 { format!(" len<={}", v.len_max) } else { String::new() };
            let _ = writeln!(f, "  {p}: {} x{}{range}{len}", v.wire, v.count);
        }
        let _ = writeln!(f, "  TACCO read:");
        for t in &st.tacco { let _ = writeln!(f, "    {t}"); }
    }
    println!("\nWrote {}.", out.display());
}
