// The Run Hand: run_command and run_recipe (hands.js runCheck, runCard, runApproved, run_recipe, writesFileOnly;
// hands-run.js runCommand, launchPlan, safeEnv), and the Hands line in the system prompt (hands.js handsPrompt).
//
// Two of Bob PR 489's fixes are in (credited in docs/handoffs/bob-489-port.md): the output the model reads keeps the
// first 5,000 and the last 20,000 characters (cap_output), and on Windows the Visual Studio 2022 CMake and MSBuild
// folders are put on PATH for a run (vs_paths).
//
// Ported so far: the Run Hand, the Files Hand (files_hand.rs), the Office Hand (office_hand.rs), the Connected apps Hand (mcp_hand.rs), the Security and privacy Hand (security_hand.rs), the Browser Hand (browser_hand.rs), the Open and use apps Hand (apps_hand.rs; no part of its own in the Hands line) and "Work without asking". Another Hand switched on, "Allow this here for today"
// and commands kept off the internet (Strict offline commands, No internet) are refused by name (mod.rs
// check_settings), so nothing runs in a way Node wouldn't.

use super::{unsupported, Built, Env};
use crate::js;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The Hands this port runs. Any other one switched on is refused by name (mod.rs check_settings).
pub const PORTED: &[&str] = &["files", "run", "office", "schedules", "mcp", "security", "apps", "browser", "routines", "maker", "packs"];

/// hands-run.js MAX_OUT: characters of output kept while it runs (the chat gets all of it live).
const MAX_OUT: usize = 400_000;
/// Bob PR 489 (Milestone 7): what the model reads is capped at 25,000 characters, keeping the first 5,000 and the last
/// 20,000, so compiler errors at the top and test summaries at the bottom both survive.
pub const OUT_CAP: usize = 25_000;
pub const HEAD_KEEP: usize = 5_000;
pub const TAIL_KEEP: usize = 20_000;

fn os_key(env: &Env) -> &'static str {
    match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

/// The Hands in Bob's order, as toolbox.json holds them: (id, label).
fn hands() -> Vec<(String, String)> {
    super::tools::data()["hands"].as_object().expect("hands").iter().map(|(id, h)| (id.clone(), h["label"].as_str().unwrap_or("").to_string())).collect()
}

fn hand_here(id: &str, os: &str) -> bool {
    super::tools::data()["hands"][id]["platforms"].as_array().is_none_or(|p| p.iter().any(|x| x == os))
}

/// hands.js handsPrompt: which Hands are on and the rules every Hand follows. `hat`: a copy of Bob, which only gets
/// what it can act on.
pub fn hands_prompt(env: &Env, hat: bool) -> Built<String> {
    let cfg = &env.cfg;
    let os = os_key(env);
    let who = super::who(cfg);
    let who_cap = match cfg.get("userName").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "The user".to_string(),
    };
    let all = hands();
    let on: Vec<&(String, String)> = all.iter().filter(|(id, _)| crate::hands::hand_on(cfg, id, os)).collect();
    if let Some((id, _)) = on.iter().find(|(id, _)| !PORTED.contains(&id.as_str())) {
        return unsupported(format!("the {id} Hand's line in the system prompt"));
    }
    let off_ids: Vec<&(String, String)> = all.iter().filter(|(id, _)| !crate::hands::hand_on(cfg, id, os)).collect();
    let hs = crate::hands::settings(cfg);
    let plain = |id: &str| hand_here(id, os) && hs["held"] != true && hs[id]["on"] != true;
    let plain_ids: Vec<&str> = off_ids.iter().map(|(id, _)| id.as_str()).filter(|id| plain(id)).collect();
    let mut why: Vec<String> = Vec::new();
    for (id, _) in off_ids.iter().filter(|(id, _)| !plain(id)) {
        let w = crate::hands::hand_off_why(cfg, id, os);
        if !why.contains(&w) {
            why.push(w);
        }
    }
    if plain_ids.len() == 1 {
        why.push(crate::hands::hand_off_why(cfg, plain_ids[0], os));
    } else if !plain_ids.is_empty() {
        why.push(if hs["enabled"] == true {
            format!("{who_cap} can turn them on in Settings, Hands.")
        } else {
            format!("Hands are off in Settings. {who_cap} can turn on \"Let Bob use Hands\" and the Hand they want in Settings, Hands.")
        });
    }
    let off_line = if !off_ids.is_empty() && !hat {
        format!(
            "\n\nHands that are off right now (you have no tool for them): {}. {} If asked for one of these, call offer_setup with hand:<its id> ({}): the app shows a card that switches it on with one press, and the job carries on after. Say in one line that it's off; don't refuse without a reason or make one up.",
            off_ids.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("; "),
            why.join(" "),
            off_ids.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")
        )
    } else {
        String::new()
    };
    let real_line = super::words::HANDS_REAL_LINE_HAT.replace("{{WHO}}", &who).replace("{{PC}}", env.os.computer_word());
    if on.is_empty() {
        return Ok(format!("{real_line}{off_line}"));
    }
    // hands-settings.js freeOn (Hands on, Work without asking on, not held): no cards, so the model is told so, with the
    // hard limits switched off named (hands.js limitsLine).
    let ask_line = if hs["free"] == true && hs["held"] != true {
        format!(" {who_cap} switched on \"work without asking\": there are no approval cards right now, so just do the job step by step with the tools and say what you did. Don't ask in words first either. The hard limits still apply: when a tool refuses, say why plainly and don't try a way round it.{}", limits_line(cfg, &who))
    } else {
        format!(
            " Every action shows a card and waits for a click, so describe the plan briefly and call the tool; don't ask in words first.{} If {who} says no, don't try another way round.",
            if hat { "" } else { " When a job needs two or more OKs, call ask_together first." }
        )
    };
    let labels = on.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("; ");
    if hat {
        return Ok(format!("\n\nHands {who} switched on: {labels}.{ask_line}{real_line}"));
    }
    // The Sort, tool packs and own tools parts are empty while only the ported Hands are on (refused above otherwise).
    let files = super::files_hand::prompt_part(env)?;
    let office = super::office_hand::prompt_part(env)?;
    let security = super::security_hand::prompt_part(cfg, os);
    let browser = super::browser_hand::prompt_part(cfg, os);
    let mcp = super::mcp_hand::prompt_part(cfg, os);
    let packs = super::packs_hand::prompt_part(env);
    let maker = super::maker_hand::prompt_part(env);
    Ok(format!("\n\nHands {who} switched on: {labels}.{files}{office}{security}{browser}{mcp}{packs}{maker}{ask_line}{real_line}{off_line}"))
}

/// hands.js limitsLine: the hard limits the user switched off, by their Settings names.
fn limits_line(cfg: &Value, who: &str) -> String {
    const LIMITS: &[(&str, &str)] = &[
        ("recycleOnly", "Recycle Bin only"),
        ("secrets", "Keep secret files private"),
        ("readOnly", "Read-only projects stay read-only"),
        ("commands", "Block dangerous commands"),
        ("sendOut", "Don't send anything out"),
        ("passwords", "Never type into password fields"),
    ];
    let off: Vec<&str> = LIMITS.iter().filter(|(k, _)| !crate::hands::limit_on(cfg, k)).map(|(_, l)| *l).collect();
    if off.is_empty() {
        String::new()
    } else {
        format!(" Limits {who} switched off: {}.", off.join("; "))
    }
}

/// hands.js writesFileOnly: a command that only writes a file (echo > x, Set-Content, python -c "open(...,'w')"):
/// write_file does that. Programs that write output as they run (npm test > log.txt, a build) still run.
pub fn writes_file_only(cmd: &str, args: &[String]) -> bool {
    let low = cmd.to_lowercase();
    let base = low.rsplit(['\\', '/']).next().unwrap_or("");
    let prog = base.strip_suffix(".exe").unwrap_or(base);
    let line = std::iter::once(cmd.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
    let t = |p: &str, f: &str, s: &str| super::jsre::test(p, f, s);
    if t(r"\b(Set-Content|Add-Content|Out-File)\b", "i", &line) && matches!(prog, "powershell" | "pwsh") {
        return true;
    }
    if matches!(prog, "cmd" | "powershell" | "pwsh" | "bash" | "sh" | "zsh") && t(r#"(^|[\s"'(;&])(echo|printf|cat|type|Write-Output)\b[^|]*?(^|[^0-9&>])>>?\s*[^\s&>]"#, "i", &line) {
        return true;
    }
    if matches!(prog, "echo" | "printf" | "tee") {
        return t(r"(^|\s)>>?\s*\S|^tee$", "", &if prog == "tee" { "tee".to_string() } else { args.join(" ") });
    }
    if matches!(prog, "python" | "python3" | "py" | "node") && args.iter().any(|x| x == "-c" || x == "-e") && t(r#"open\([^)]*,\s*['"][wax]b?\+?['"]|\.write_text\(|writeFileSync\("#, "", &line) {
        return true;
    }
    false
}

/// A command the model asked for, as hands.js runCheck reads it.
pub struct Ask {
    pub cmd: String,
    pub args: Vec<String>,
    pub cwd: String,
}

fn ask_of(args: &Value) -> Ask {
    let s = |v: Option<&Value>| match v {
        None | Some(Value::Null) => String::new(),
        Some(v) if !js::truthy(Some(v)) => String::new(),
        Some(v) => js::string(Some(v)),
    };
    let list = match args.get("args") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(|x| js::string(Some(x))).collect(),
        Some(v) => vec![js::string(Some(v))],
    };
    Ask { cmd: s(args.get("cmd")), args: list, cwd: s(args.get("cwd")) }
}

fn cx(env: &Env) -> Built<crate::hands::Cx<'_>> {
    let Some(m) = env.machine.as_ref() else { return unsupported("running a command without the computer's details") };
    Ok(crate::hands::Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() })
}

/// hands.js runCheck: Err(why) is what Node throws (the call answers "Error: why").
pub fn run_check(env: &Env, args: &Value) -> Built<Result<(Ask, crate::hands::CmdOk), String>> {
    let os = os_key(env);
    if !crate::hands::hand_on(&env.cfg, "run", os) {
        return Ok(Err(crate::hands::hand_off_why(&env.cfg, "run", os)));
    }
    let a = ask_of(args);
    if writes_file_only(&a.cmd, &a.args) {
        return Ok(Err("Not run: this command only writes a file. Use write_file (path, content) to write one, or edit_file to change one. run_command is for running programs.".into()));
    }
    let cx = cx(env)?;
    let arg_list = Value::Array(a.args.iter().map(|x| json!(x)).collect());
    Ok(match crate::hands::check_command(&cx, &json!(a.cmd), &arg_list, &a.cwd) {
        Ok(c) => Ok((a, c)),
        Err(why) => Err(why),
    })
}

/// hands.js runCard: the OK card's words and the exact command, after the text field the card starts with.
pub fn card(c: &crate::hands::CmdOk, cwd: &str, why: Option<&Value>) -> (String, Value) {
    let why = match why {
        Some(w) if js::truthy(Some(w)) => format!(" ({})", js::slice(&js::string(Some(w)), 200)),
        _ => String::new(),
    };
    (format!("Run this {}{why}. Output shows live, with a Stop button. Not as administrator.", c.kind), json!({ "command": c.line, "cwd": cwd, "hand": true }))
}

/// hands.js approvalGroup for run_command: one program in one folder.
pub fn approval_group(args: &Value) -> String {
    let a = ask_of(args);
    format!("run:{}|{}", a.cmd.to_lowercase(), a.cwd.to_lowercase())
}

/// The saved command a run_recipe call names (hands.js loadRecipes), or why there is none.
fn recipe(env: &Env, name: &str) -> Result<Value, String> {
    let all = crate::hands::recipes(&env.cfg);
    all.iter().find(|r| js::string(r.get("name")).to_lowercase() == name.to_lowercase()).cloned().ok_or_else(|| {
        let saved: Vec<String> = all.iter().map(|r| js::string(r.get("name"))).collect();
        format!("No recipe called \"{name}\". Saved: {}.", if saved.is_empty() { "none yet".to_string() } else { saved.join(", ") })
    })
}

/// run_recipe's check: None for a list (no card), Some(card) for a run.
pub fn recipe_check(env: &Env, args: &Value) -> Built<Result<Option<(String, Value)>, String>> {
    let os = os_key(env);
    if !crate::hands::hand_on(&env.cfg, "run", os) {
        return Ok(Err(crate::hands::hand_off_why(&env.cfg, "run", os)));
    }
    if args.get("action").and_then(Value::as_str) == Some("list") {
        return Ok(Ok(None));
    }
    let name = js::string(args.get("name"));
    let r = match recipe(env, &name) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let (_, c) = match run_check(env, &r)? {
        Ok(x) => x,
        Err(e) => return Ok(Err(e)),
    };
    Ok(Ok(Some(card(&c, &js::string(r.get("cwd")), Some(&json!(format!("recipe \"{}\"", js::string(r.get("name")))))))))
}

pub fn recipe_group(args: &Value) -> String {
    format!("recipe:{}", js::string_or_empty(args.get("name")).to_lowercase())
}

/// run_recipe's run: the list, or the saved command run as approved.
pub fn recipe_run(env: &Env, args: &Value, emit: &dyn Fn(Value), stop: &AtomicBool) -> Built<Result<String, String>> {
    let os = os_key(env);
    if !crate::hands::hand_on(&env.cfg, "run", os) {
        return Ok(Err(crate::hands::hand_off_why(&env.cfg, "run", os)));
    }
    if args.get("action").and_then(Value::as_str) == Some("list") {
        let all = crate::hands::recipes(&env.cfg);
        if all.is_empty() {
            return Ok(Ok("No recipes saved yet. The user can save one from a command card or in Settings, Hands.".into()));
        }
        let line = |r: &Value| {
            let mut parts = vec![js::string(r.get("cmd"))];
            parts.extend(r.get("args").and_then(Value::as_array).into_iter().flatten().map(|x| js::string(Some(x))));
            format!("{}: {} (in {})", js::string(r.get("name")), parts.join(" "), js::string(r.get("cwd")))
        };
        return Ok(Ok(all.iter().map(line).collect::<Vec<_>>().join("\n")));
    }
    let r = match recipe(env, &js::string(args.get("name"))) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    run(env, &r, emit, stop)
}

/// Bob PR 489's capOutput: over 25,000 characters, the first 5,000 and the last 20,000 with a marker between.
pub fn cap_output(s: &str) -> String {
    let n = js::len16(s);
    if n <= OUT_CAP {
        return s.to_string();
    }
    let dropped = n - HEAD_KEEP - TAIL_KEEP;
    format!("{}\n... [truncated {dropped} chars] ...\n{}", js::slice(s, HEAD_KEEP), js::slice_from(s, n - TAIL_KEEP))
}

/// hands-run.js safeEnv: the environment, minus anything that looks like a key, token or password; then Bob PR 489's
/// Visual Studio folders on Windows.
pub fn safe_env(env: &std::collections::BTreeMap<String, String>, windows: bool, vs: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = env
        .iter()
        .filter(|(k, _)| !super::jsre::test("(KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD_|CREDENTIAL|AUTH)", "i", k) || super::jsre::test("^(PATH|PATHEXT|PWD|OLDPWD)$", "i", k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if windows && !vs.is_empty() {
        let at = out.iter().position(|(k, _)| k.eq_ignore_ascii_case("PATH"));
        let path = at.map(|i| out[i].1.clone()).unwrap_or_default();
        let have: Vec<String> = path.split(';').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
        let missing: Vec<&String> = vs.iter().filter(|d| !have.contains(&d.to_lowercase())).collect();
        if !missing.is_empty() {
            let joined = missing.iter().map(|s| s.as_str()).chain((!path.is_empty()).then_some(path.as_str())).collect::<Vec<_>>().join(";");
            match at {
                Some(i) => out[i].1 = joined,
                None => out.push(("PATH".into(), joined)),
            }
        }
    }
    out
}

/// Bob PR 489 (Milestone 9): Visual Studio 2022's CMake\bin and MSBuild\Current\Bin, where they are on disk.
pub fn vs_paths(exists: &dyn Fn(&Path) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    for root in [r"C:\Program Files\Microsoft Visual Studio\2022", r"C:\Program Files (x86)\Microsoft Visual Studio\2022"] {
        for edition in ["Community", "Professional", "Enterprise", "BuildTools"] {
            for tail in [r"Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin", r"MSBuild\Current\Bin"] {
                let d = format!(r"{root}\{edition}\{tail}");
                if exists(Path::new(&d)) {
                    out.push(d);
                }
            }
        }
    }
    out
}

/// hands-run.js launchPlan: how to start it without a shell.
pub fn launch_plan(cmd: &str, args: &[String], windows: bool) -> (String, Vec<String>) {
    let ext = Path::new(cmd).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    let with = |file: &str, pre: &[&str]| (file.to_string(), pre.iter().map(|s| s.to_string()).chain([cmd.to_string()]).chain(args.iter().cloned()).collect());
    match ext.as_str() {
        ".ps1" => with(if windows { "powershell.exe" } else { "pwsh" }, &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]),
        ".py" => with(if windows { "python" } else { "python3" }, &[]),
        ".js" | ".mjs" | ".cjs" => with("node", &[]),
        ".sh" => with("bash", &[]),
        ".bat" | ".cmd" if windows => {
            let q = |s: &str| if s.is_empty() || s.chars().any(char::is_whitespace) { format!("\"{s}\"") } else { s.to_string() };
            let line = std::iter::once(cmd).chain(args.iter().map(String::as_str)).map(q).collect::<Vec<_>>().join(" ");
            ("cmd.exe".into(), vec!["/d".into(), "/s".into(), "/c".into(), format!("\"{line}\"")])
        }
        _ => (cmd.to_string(), args.to_vec()),
    }
}

/// What a run came to (hands-run.js runCommand's answer).
pub struct Done {
    pub code: Option<i32>,
    pub out: String,
    pub killed: &'static str,
    pub why: String,
}

/// ANSI colour and title codes, taken out of what a program prints.
fn strip_ansi(s: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07").unwrap()).replace_all(s, "").into_owned()
}

/// hands-run.js runCommand: runs it with no shell, sends output as it comes, and stops it (and all it started) on
/// Stop or past the time limit. Never fails for the program's own failure.
pub fn run_command(cmd: &str, args: &[String], cwd: &str, envs: &[(String, String)], limit: Duration, stop: &AtomicBool, on_output: &dyn Fn(&str)) -> Done {
    let windows = cfg!(windows);
    let full = if Path::new(cmd).is_absolute() || !cmd.contains(['/', '\\']) { cmd.to_string() } else { js::ps(&js::resolve(&Path::new(cwd).join(cmd))) };
    let (file, argv) = launch_plan(&full, args, windows);
    let mut c = Command::new(&file);
    c.args(&argv).current_dir(cwd).env_clear().envs(envs.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Done { code: None, out: String::new(), killed: "", why: format!("Couldn't find the program {cmd}.") },
        Err(e) => return Done { code: None, out: String::new(), killed: "", why: e.to_string() },
    };
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    for pipe in [child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>), child.stderr.take().map(|e| Box::new(e) as Box<dyn Read + Send>)].into_iter().flatten() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 8192];
            let mut carry: Vec<u8> = Vec::new();
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        carry.extend_from_slice(&buf[..n]);
                        // Send whole UTF-8 characters only; a split one waits for its other bytes.
                        let good = match std::str::from_utf8(&carry) {
                            Ok(_) => carry.len(),
                            Err(e) if e.error_len().is_none() => e.valid_up_to(),
                            Err(_) => carry.len(),
                        };
                        let text = String::from_utf8_lossy(&carry[..good]).into_owned();
                        carry.drain(..good);
                        if !text.is_empty() && tx.send(text).is_err() {
                            break;
                        }
                    }
                }
            }
            if !carry.is_empty() {
                let _ = tx.send(String::from_utf8_lossy(&carry).into_owned());
            }
        }));
    }
    drop(tx);
    let mut out = String::new();
    let mut keep = |t: &str| {
        let t = strip_ansi(t);
        out.push_str(&t);
        if js::len16(&out) > MAX_OUT {
            out = format!("[...earlier output cut...]\n{}", js::slice_from(&out, js::len16(&out) - MAX_OUT));
        }
        on_output(&t);
    };
    let started = Instant::now();
    let mut killed = "";
    let code = loop {
        while let Ok(t) = rx.try_recv() {
            keep(&t);
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) => {}
            Err(_) => break None,
        }
        if killed.is_empty() {
            if stop.load(Ordering::SeqCst) {
                killed = "stopped";
                super::run_code::kill_tree(&mut child);
            } else if started.elapsed() >= limit {
                killed = "timeout";
                super::run_code::kill_tree(&mut child);
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    if !killed.is_empty() && !windows {
        super::run_code::kill_tree(&mut child);
    }
    for r in readers {
        let _ = r.join();
    }
    while let Ok(t) = rx.try_recv() {
        keep(&t);
    }
    Done { code, out, killed, why: String::new() }
}

/// hands.js runApproved: checked again right before it starts, run with its output live in the chat, kept in the run
/// log, and answered in Bob's words.
pub fn run(env: &Env, args: &Value, emit: &dyn Fn(Value), stop: &AtomicBool) -> Built<Result<String, String>> {
    let (a, c) = match run_check(env, args)? {
        Ok(x) => x,
        Err(e) => return Ok(Err(e)),
    };
    let Some(m) = env.machine.as_ref() else { return unsupported("running a command without the computer's details") };
    let id = super::live::new_uuid()[..8].to_string();
    emit(json!({ "type": "run-start", "runId": id, "line": c.line, "cwd": a.cwd }));
    let minutes = crate::hands::settings(&env.cfg)["timeoutMin"].as_u64().unwrap_or(15);
    let windows = env.os == super::Os::Win;
    let vs = if windows { vs_paths(&|p| p.is_dir()) } else { Vec::new() };
    let envs = safe_env(&m.env, windows, &vs);
    let res = run_command(&a.cmd, &a.args, &a.cwd, &envs, Duration::from_secs(minutes * 60), stop, &|t| emit(json!({ "type": "run-output", "runId": id, "text": t })));
    emit(json!({ "type": "run-end", "runId": id, "code": res.code, "killed": res.killed, "why": res.why, "offline": false }));
    save_run(env, json!({ "id": id, "at": js::now_ms(), "line": c.line, "cwd": a.cwd, "code": res.code, "killed": res.killed, "why": res.why }));
    if !res.why.is_empty() {
        return Ok(Ok(format!("It didn't start: {}", res.why)));
    }
    let tail = cap_output(&res.out);
    let head = match res.killed {
        "stopped" => "Stopped by the user.".to_string(),
        "timeout" => format!("Stopped: it ran past the {minutes}-minute limit."),
        _ => match res.code {
            Some(0) => "Finished with exit code 0 (success).".to_string(),
            Some(n) => format!("Finished with exit code {n}."),
            None => "Finished with exit code null.".to_string(),
        },
    };
    Ok(Ok(format!("{head}\nOutput (end):\n{}", if tail.is_empty() { "(no output)" } else { &tail })))
}

/// hands.js saveRun: the run log (hands-runs.json, newest last, the last 50).
fn save_run(env: &Env, row: Value) {
    let f = env.home.data_dir.join("hands-runs.json");
    let mut all = crate::home::read_json(&f).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    all.push(row);
    let from = all.len().saturating_sub(50);
    let _ = std::fs::create_dir_all(&env.home.data_dir);
    // Inside the turn's change record, as Node's saveFile is (Undo can put the old log back).
    super::turn_changes::before_change(&f);
    let _ = crate::saving::save_json(&f, &Value::Array(all[from..].to_vec()), 1);
    super::turn_changes::after_change(&f);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_that_only_writes_a_file_goes_to_write_file() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(writes_file_only("powershell", &v(&["-Command", "Set-Content a.txt hi"])));
        assert!(writes_file_only("bash", &v(&["-c", "echo hi > a.txt"])));
        assert!(writes_file_only("python", &v(&["-c", "open('a.txt','w').write('x')"])));
        assert!(!writes_file_only("npm", &v(&["test"])));
        assert!(!writes_file_only("bash", &v(&["-c", "npm test 2>&1 | tail"])));
        assert!(!writes_file_only("node", &v(&["-e", "console.log(1)"])));
    }

    #[test]
    fn output_over_the_cap_keeps_its_head_and_tail() {
        let under = "x".repeat(OUT_CAP);
        assert_eq!(cap_output(&under), under);
        let big = format!("{}{}{}", "a".repeat(HEAD_KEEP), "m".repeat(35_000), "z".repeat(TAIL_KEEP));
        let out = cap_output(&big);
        assert!(out.starts_with(&"a".repeat(HEAD_KEEP)));
        assert!(out.ends_with(&"z".repeat(TAIL_KEEP)));
        assert!(out.contains("\n... [truncated 35000 chars] ...\n"));
        assert_eq!(cap_output(""), "");
    }

    #[test]
    fn secrets_stay_out_of_a_run_and_vs_folders_go_first_on_windows() {
        let mut e = std::collections::BTreeMap::new();
        e.insert("PATH".to_string(), r"C:\Windows".to_string());
        e.insert("OPENAI_API_KEY".to_string(), "k".to_string());
        e.insert("HOME".to_string(), "/h".to_string());
        let vs = vec![r"C:\VS\MSBuild\Current\Bin".to_string()];
        let out = safe_env(&e, true, &vs);
        assert!(!out.iter().any(|(k, _)| k == "OPENAI_API_KEY"));
        assert_eq!(out.iter().find(|(k, _)| k == "PATH").unwrap().1, r"C:\VS\MSBuild\Current\Bin;C:\Windows");
        let again = safe_env(&out.into_iter().collect(), true, &vs);
        assert_eq!(again.iter().find(|(k, _)| k == "PATH").unwrap().1, r"C:\VS\MSBuild\Current\Bin;C:\Windows");
        assert_eq!(safe_env(&e, false, &vs).iter().find(|(k, _)| k == "PATH").unwrap().1, r"C:\Windows");
    }

    #[test]
    fn scripts_start_through_their_interpreter() {
        assert_eq!(launch_plan("/p/a.py", &["x".into()], false), ("python3".to_string(), vec!["/p/a.py".to_string(), "x".to_string()]));
        assert_eq!(launch_plan("git", &["status".into()], false), ("git".to_string(), vec!["status".to_string()]));
        assert_eq!(launch_plan(r"C:\a b\go.bat", &["x".into()], true).1, vec!["/d", "/s", "/c", "\"\"C:\\a b\\go.bat\" x\""]);
    }
}
