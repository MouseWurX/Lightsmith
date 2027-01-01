//! Runs a list of coding jobs one after another with nobody watching, each in a new folder of its own with the file tools
//! and run_command, and keeps the folders and the whole chats. Commands run in a sandbox with no internet, tried first:
//! where it doesn't hold, nothing starts (crates/brain/src/coding_jobs.rs). docs/coding-jobs.md has the whole of it.
//!
//!     cargo run --release -p lightsmith-brain --example coding_jobs -- <server> <jobs.jsonl> <folder> [options]
//!     cargo run --release -p lightsmith-brain --example coding_jobs -- --check <folder> [--tools DIR] [--try "python --version"]
//!
//!     --check             only tries the sandbox, with no model
//!     --try COMMAND       with --check: runs this in the sandbox too (again for more)
//!     --tools DIR         a folder of programs the commands may use (again for more)
//!     --env KEY=VALUE     more for the commands' environment (again for more)
//!     --model NAME        the name the app words its requests for, such as qwen4:35b (default: what the server says)
//!     --effort low|medium|high|extreme   (default high)
//!     --command-minutes 1|5|15|30|60|120   the most one command may take (default 30)
//!     --memory-gb N       the most memory one command may hold, on Windows (default 4)
//!     --settings FILE     settings.json keys to add to each job's fresh profile
//!     --only ID           one job

use lightsmith_brain::coding_jobs::{jobs, How, Run, MINUTES};
use lightsmith_brain::{job_box, trial, Machine};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == job_box::INSIDE) {
        println!("{}", job_box::inside(&args.skip(1).collect::<Vec<_>>()));
        return Ok(());
    }
    let (mut plain, mut opts, mut tools, mut env, mut tries, mut check) = (Vec::new(), Map::new(), Vec::<PathBuf>::new(), Vec::new(), Vec::new(), false);
    while let Some(a) = args.next() {
        let Some(k) = a.strip_prefix("--") else {
            plain.push(a);
            continue;
        };
        if k == "check" {
            check = true;
            continue;
        }
        let v = args.next().ok_or(format!("--{k} needs a value"))?;
        match k {
            "tools" => tools.push(v.into()),
            "try" => tries.push(v),
            "env" => env.push(v.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())).ok_or("--env is KEY=VALUE")?),
            "model" | "effort" | "command-minutes" | "memory-gb" | "settings" | "only" => drop(opts.insert(k.into(), json!(v))),
            _ => return Err(format!("no option --{k}")),
        }
    }
    let opt = |k: &str| opts.get(k).and_then(Value::as_str);
    let number = |k: &str, or: u64| opt(k).map_or(Ok(or), |v| v.parse::<u64>().ok().filter(|n| *n > 0 && *n <= 1024).ok_or(format!("--{k} is a number")));
    let (command_minutes, memory_gb) = (number("command-minutes", 30)?, number("memory-gb", 4)?);
    if !MINUTES.contains(&command_minutes) {
        return Err(format!("--command-minutes is one of {MINUTES:?}"));
    }
    let effort = opt("effort").unwrap_or("high").to_string();
    if !["low", "medium", "high", "extreme"].contains(&effort.as_str()) {
        return Err(format!("--effort is low, medium, high or extreme, not {effort}"));
    }
    let settings: Value = opt("settings").map_or(Ok(json!({})), |f| serde_json::from_str(&trial::read(f)?).map_err(|e| format!("{f}: {e}")))?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let how = |model: String, ctx: u64| How { settings, model, effort, ctx, command_minutes, memory_gb, tools, env };

    if check {
        let [out] = plain.as_slice() else { return Err("use: --check <folder> [--tools DIR] [--try COMMAND]".into()) };
        let mut run = Run::open(Path::new(out), how(String::new(), 0), Machine::this_computer(), &me)?;
        println!("{}", json!({ "sandbox": "holds", "inside": run.held }));
        for t in &tries {
            println!("{}", run.attempt(t)?);
        }
        return Ok(());
    }
    if !tries.is_empty() {
        return Err("--try goes with --check".into());
    }
    let [server, file, out] = plain.as_slice() else { return Err("use: <server> <jobs.jsonl> <folder> [options], or --check <folder>".into()) };
    let mut list = jobs(&trial::read(file)?, file)?;
    list.retain(|j| opt("only").is_none_or(|id| id == j.id));
    if list.is_empty() {
        return Err("there is no job to do".into());
    }
    let door = trial::Door::open(server, 0)?;
    if !door.healthy() {
        return Err(format!("{server} isn't ready: /health doesn't say ok"));
    }
    let model = match opt("model") {
        Some(m) => m.to_string(),
        None => door.json("/v1/models")?["data"][0]["id"].as_str().ok_or("the server names no model; give --model")?.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
    };
    let ctx = door.json("/props").ok().and_then(|p| p["default_generation_settings"]["n_ctx"].as_u64()).unwrap_or(32768);
    eprintln!("{} jobs on {model}, {ctx} tokens of context", list.len());
    let mut run = Run::open(Path::new(out), how(model, ctx), Machine::this_computer(), &me)?;
    eprintln!("the sandbox holds: {}", run.held);
    run.all(&list, &door)
}
