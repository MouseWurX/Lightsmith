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
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The Hands this port runs. Any other one switched on is refused by name (mod.rs check_settings).
pub const PORTED: &[&str] = &["files", "sort", "run", "office", "schedules", "mcp", "security", "apps", "browser", "routines", "maker", "packs"];

/// hands-run.js MAX_OUT: characters of output kept while it runs (the chat gets all of it live).
const MAX_OUT: usize = 400_000;
/// Bob PR 489 (Milestone 7): what the model reads is capped at 25,000 characters, keeping the first 5,000 and the last
/// 20,000, so compiler errors at the top and test summaries at the bottom both survive.
pub const OUT_CAP: usize = 25_000;
pub const HEAD_KEEP: usize = 5_000;
pub const TAIL_KEEP: usize = 20_000;

pub(crate) fn os_key(env: &Env) -> &'static str {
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
    let sort = super::sort_hand::prompt_part(env)?;
    let office = super::office_hand::prompt_part(env)?;
    let security = super::security_hand::prompt_part(cfg, os);
    let browser = super::browser_hand::prompt_part(cfg, os);
    let mcp = super::mcp_hand::prompt_part(cfg, os);
    let packs = super::packs_hand::prompt_part(env);
    let maker = super::maker_hand::prompt_part(env);
    Ok(format!("\n\nHands {who} switched on: {labels}.{files}{sort}{office}{security}{browser}{mcp}{packs}{maker}{ask_line}{real_line}{off_line}"))
}

/// hands.js limitsLine: the hard limits the user switched off. Lightsmith says what each one now allows, because the
/// limit's own name ("Don't send anything out") read as a ban (Models issue 190: a model stopped before Send).
fn limits_line(cfg: &Value, who: &str) -> String {
    const LIMITS: &[(&str, &str)] = &[
        ("recycleOnly", "deleting files for good, not only to the Recycle Bin"),
        ("secrets", "reading secret files such as keys and passwords files"),
        ("readOnly", "changing read-only projects"),
        ("commands", "running commands that are normally blocked as dangerous"),
        ("sendOut", "sending things out: forms, messages and posts"),
        ("passwords", "typing into password fields"),
    ];
    let off: Vec<&str> = LIMITS.iter().filter(|(k, _)| !crate::hands::limit_on(cfg, k)).map(|(_, l)| *l).collect();
    if off.is_empty() {
        String::new()
    } else {
        let mut w = who.chars();
        let who = w.next().map(|c| c.to_uppercase().chain(w).collect::<String>()).unwrap_or_default();
        format!(" {who} switched off limits, so these are allowed: {}.", off.join("; "))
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
    let mut a = ask_of(args);
    if let Some(b) = env.machine.as_ref().and_then(|m| m.job_box.as_ref()).filter(|_| a.cwd.is_empty()) {
        a.cwd = js::ps(&b.folder);
    }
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
    run_command_in(cmd, args, cwd, envs, limit, stop, on_output, None)
}

/// Puts a command inside a sandbox: the program and its arguments in, what to start out. None: it can't be.
pub type Wrap<'a> = &'a dyn Fn(&str, &[String]) -> Option<(String, Vec<String>)>;

/// run_command, inside the sandbox `offline` puts it in, when there is one.
#[allow(clippy::too_many_arguments)]
pub fn run_command_in(cmd: &str, args: &[String], cwd: &str, envs: &[(String, String)], limit: Duration, stop: &AtomicBool, on_output: &dyn Fn(&str), offline: Option<Wrap>) -> Done {
    let windows = cfg!(windows);
    let full = if Path::new(cmd).is_absolute() || !cmd.contains(['/', '\\']) { cmd.to_string() } else { js::ps(&js::resolve(&Path::new(cwd).join(cmd))) };
    let (file, argv) = match full.to_lowercase() {
        // The sandbox program quotes each argument itself, so the script goes to cmd as plain ones; "call" keeps cmd from
        // taking the quotes round a path with a space for its own.
        f if windows && offline.is_some() && (f.ends_with(".bat") || f.ends_with(".cmd")) => ("cmd.exe".into(), ["/d", "/c", "call", &full].iter().map(|s| s.to_string()).chain(args.iter().cloned()).collect()),
        _ => launch_plan(&full, args, windows),
    };
    let (file, argv) = match offline {
        Some(wrap) => match wrap(&file, &argv) {
            Some(p) => p,
            // Asked to run offline, but no sandbox wraps it: it doesn't run (never unprotected).
            None => return Done { code: None, out: String::new(), killed: "", why: "Not run: it was to run without internet, but the sandbox program isn't ready on this computer, so it would have had internet.".into() },
        },
        None => (file, argv),
    };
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
    // A sandboxed command ends with this program too, however it ends.
    #[cfg(windows)]
    let _tied = offline.and_then(|_| crate::job_object::Job::kill_on_close(&child));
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
    // Registered so Stop on the run's own card (POST /api/hands/stop) and the Hands page's list can reach it.
    let mine = Registered::new(&id, &c.line, &a.cwd);
    emit(json!({ "type": "run-start", "runId": id, "line": c.line, "cwd": a.cwd }));
    let minutes = crate::hands::settings(&env.cfg)["timeoutMin"].as_u64().unwrap_or(15);
    let windows = env.os == super::Os::Win;
    let vs = if windows { vs_paths(&|p| p.is_dir()) } else { Vec::new() };
    let mut envs = safe_env(&m.env, windows, &vs);
    // Commands without internet (hands-run.js commandNet): where this computer has no sandbox to run it offline, it
    // doesn't run at all.
    let boxed = m.job_box.as_deref();
    let net_off = boxed.is_some() || command_net_off(&env.cfg);
    let way = if boxed.is_some() {
        "box"
    } else if net_off { offline_way_here(m) } else { "" };
    if net_off && way.is_empty() {
        return Ok(Err(no_sandbox_line(&env.cfg).to_string()));
    }
    // Windows: the sandbox sees the command's folder and its own temp folder, and may read the program's folder.
    let mut exe = String::new();
    if way == "appcontainer" {
        let Some(x) = ensure_sandbox(&env.home.data_dir, m) else { return Ok(Err(no_sandbox_line(&env.cfg).to_string())) };
        let tmp = env.home.data_dir.join("sandbox-tmp");
        let _ = std::fs::create_dir_all(&tmp);
        for dir in [a.cwd.clone(), js::ps(&tmp)] {
            if !grant_folder(&x, &dir, true) {
                return Ok(Err(format!("Not run: the sandbox couldn't be given {dir}.")));
            }
        }
        if Path::new(&a.cmd).is_absolute() {
            if let Some(p) = Path::new(&a.cmd).parent() {
                grant_folder(&x, &js::ps(p), false);
            }
        }
        envs.retain(|(k, _)| !k.eq_ignore_ascii_case("TEMP") && !k.eq_ignore_ascii_case("TMP"));
        envs.push(("TEMP".into(), js::ps(&tmp)));
        envs.push(("TMP".into(), js::ps(&tmp)));
        exe = js::ps(&x);
    }
    if let Some(b) = boxed {
        b.set_env(&mut envs);
    }
    let wrap = |f: &str, argv: &[String]| match boxed {
        Some(b) => b.wrap(f, argv, &a.cwd),
        None => offline_plan(f, argv, way, &exe, &a.cwd),
    };
    let emit_out = |t: &str| emit(json!({ "type": "run-output", "runId": id, "text": t }));
    let either = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    let res = std::thread::scope(|sc| {
        // Stop reaches the run either way: the job's own Stop, or Stop on its card.
        sc.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) || mine.flag.load(Ordering::SeqCst) {
                    either.store(true, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let r = run_command_in(&a.cmd, &a.args, &a.cwd, &envs, Duration::from_secs(minutes * 60), &either, &emit_out, if net_off { Some(&wrap) } else { None });
        done.store(true, Ordering::SeqCst);
        r
    });
    let offline = net_off && res.why.is_empty();
    emit(json!({ "type": "run-end", "runId": id, "code": res.code, "killed": res.killed, "why": res.why, "offline": offline }));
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
    let net_line = if offline && boxed.is_some() {
        format!("\n{}", crate::job_box::RAN)
    } else if offline {
        let app = way == "appcontainer";
        format!(
            "\nIt ran without internet ({}){}. If it failed for want of the internet{}, say so: {}.",
            offline_why(&env.cfg),
            if app { ", in a Windows sandbox that sees only the folder it ran in" } else { "" },
            if app { " or of files in another folder" } else { "" },
            if no_internet_on(&env.cfg) { "the person can switch No internet off in Settings, Online services" } else { "the person can turn on Web, or switch Strict offline commands off in Settings, Hands" }
        )
    } else {
        String::new()
    };
    Ok(Ok(format!("{head}\nOutput (end):\n{}{net_line}", if tail.is_empty() { "(no output)" } else { &tail })))
}

// ---------------------------------------------------------------- commands without internet (hands-run.js)

/// A Mac sandbox that denies every network use.
const MAC_NO_NET: &str = "(version 1)(allow default)(deny network*)";

/// hands-run.js commandNet: commands run without internet while No internet is on, or Strict offline commands is on
/// and Web search is off.
pub fn command_net_off(cfg: &Value) -> bool {
    cfg.pointer("/noInternet/on") == Some(&Value::Bool(true)) || (cfg.pointer("/hands/strictOffline") == Some(&Value::Bool(true)) && cfg.get("webSearch") != Some(&Value::Bool(true)))
}

fn no_internet_on(cfg: &Value) -> bool {
    cfg.pointer("/noInternet/on") == Some(&Value::Bool(true))
}

/// hands-run.js offlineWhy.
fn offline_why(cfg: &Value) -> &'static str {
    if no_internet_on(cfg) {
        "No internet is on"
    } else {
        "Strict offline commands is on and Web is off"
    }
}

/// hands-run.js noSandboxLine.
fn no_sandbox_line(cfg: &Value) -> &'static str {
    if no_internet_on(cfg) {
        "Not run: No internet is on, and this computer can't run commands in a sandbox without internet yet. Switch No internet off in Settings, Online services to run it."
    } else {
        "Not run: \"Strict offline commands\" is on and Web is off, and this computer can't run commands in a sandbox without internet yet. Turn on Web, or switch Strict offline commands off in Settings, Hands."
    }
}

/// hands-run.js offlineWay: how this system keeps a command off the internet: "unshare-c" or "unshare" (Linux, its own
/// empty network as your own user), "sandbox-exec" (Mac), "appcontainer" (Windows), or "" (none here). `probe` runs
/// a program and says whether it exited 0. BOB_NO_SANDBOX=1 in the computer's environment acts like a system with none.
pub fn offline_way(platform: &str, env: &std::collections::BTreeMap<String, String>, probe: &dyn Fn(&str, &[&str]) -> bool) -> &'static str {
    if env.get("BOB_NO_SANDBOX").map(String::as_str) == Some("1") {
        return "";
    }
    match platform {
        "win32" => "appcontainer",
        "linux" if probe("unshare", &["--map-current-user", "-n", "true"]) => "unshare-c",
        "linux" if probe("unshare", &["-rn", "true"]) => "unshare",
        "darwin" if probe("sandbox-exec", &["-p", MAC_NO_NET, "true"]) => "sandbox-exec",
        _ => "",
    }
}

/// offlineWay on this computer, looked up once.
fn offline_way_here(m: &crate::Machine) -> &'static str {
    static WAY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    if m.env.get("BOB_NO_SANDBOX").map(String::as_str) == Some("1") {
        return "";
    }
    WAY.get_or_init(|| {
        let probe = |f: &str, a: &[&str]| {
            let mut c = Command::new(f);
            c.args(a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            c.status().is_ok_and(|s| s.success())
        };
        offline_way(&m.platform, &m.env, &probe)
    })
}

/// hands-run.js offlinePlan: the command wrapped in the sandbox. None when the way needs a program that isn't there.
pub fn offline_plan(file: &str, argv: &[String], way: &str, exe: &str, cwd: &str) -> Option<(String, Vec<String>)> {
    let wrap = |f: &str, head: &[&str]| -> (String, Vec<String>) {
        let mut a: Vec<String> = head.iter().map(|s| s.to_string()).collect();
        a.push(file.to_string());
        a.extend(argv.iter().cloned());
        (f.to_string(), a)
    };
    match way {
        "appcontainer" if !exe.is_empty() => Some(wrap(exe, &["run", cwd, "--"])),
        "unshare-c" => Some(wrap("unshare", &["--map-current-user", "-n", "--"])),
        "unshare" => Some(wrap("unshare", &["-rn", "--"])),
        "sandbox-exec" => Some(wrap("sandbox-exec", &["-p", MAC_NO_NET])),
        _ => None,
    }
}

/// win-offline.js ensureSandbox: the Windows sandbox program (an AppContainer with no network, data/win-offline.cs,
/// Bob's own), built with the C# compiler that comes with Windows into the data folder the first time it's needed and
/// again when its source changes. Nothing is downloaded. None when it can't be built here.
pub(crate) fn ensure_sandbox(data_dir: &Path, m: &crate::Machine) -> Option<PathBuf> {
    const SRC: &str = include_str!("../../data/win-offline.cs");
    let bin = data_dir.join("bin");
    let exe = bin.join("bob-offline.exe");
    let stamp = bin.join("bob-offline.exe.src");
    let want = crate::hash::sha256_hex(SRC.as_bytes())[..16].to_string();
    if exe.exists() && std::fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == want) {
        return Some(exe);
    }
    let win = m.env.get("WINDIR").or_else(|| m.env.get("SystemRoot")).cloned().unwrap_or_else(|| "C:\\Windows".into());
    let csc = ["Framework64", "Framework"].iter().map(|fw| Path::new(&win).join("Microsoft.NET").join(fw).join("v4.0.30319").join("csc.exe")).find(|p| p.exists())?;
    std::fs::create_dir_all(&bin).ok()?;
    let src = bin.join("win-offline.cs");
    std::fs::write(&src, SRC).ok()?;
    let mut c = Command::new(csc);
    c.args(["/nologo", "/optimize+", "/platform:anycpu", "/target:exe"]).arg(format!("/out:{}", js::ps(&exe))).arg(&src).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    if !c.status().is_ok_and(|s| s.success()) || !exe.exists() {
        return None;
    }
    std::fs::write(&stamp, want).ok()?;
    Some(exe)
}

/// win-offline.js grantFolder: let the sandbox read (or change) a folder.
fn grant_folder(exe: &Path, dir: &str, change: bool) -> bool {
    let mut c = Command::new(exe);
    c.args(["grant", dir, if change { "change" } else { "read" }]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.status().is_ok_and(|s| s.success())
}

// ---------------------------------------------------------------- what is running (hands.js running, stopRun)

struct Live {
    flag: std::sync::Arc<AtomicBool>,
    line: String,
    cwd: String,
    started: i64,
}

fn running_list() -> &'static std::sync::Mutex<Vec<(String, Live)>> {
    static R: std::sync::OnceLock<std::sync::Mutex<Vec<(String, Live)>>> = std::sync::OnceLock::new();
    R.get_or_init(Default::default)
}

/// One run in the list while it lasts; it leaves the list when dropped.
struct Registered {
    id: String,
    flag: std::sync::Arc<AtomicBool>,
}

impl Registered {
    fn new(id: &str, line: &str, cwd: &str) -> Self {
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        running_list().lock().unwrap().push((id.to_string(), Live { flag: flag.clone(), line: line.into(), cwd: cwd.into(), started: js::now_ms() as i64 }));
        Registered { id: id.to_string(), flag }
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        running_list().lock().unwrap().retain(|(id, _)| *id != self.id);
    }
}

/// hands.js runningNow: the commands running now, oldest first ({ id, line, cwd, started }).
pub fn running_now() -> Vec<Value> {
    running_list().lock().unwrap().iter().map(|(id, r)| json!({ "id": id, "line": r.line, "cwd": r.cwd, "started": r.started })).collect()
}

/// hands.js stopRun: stops one running command by its run id. False when none has that id.
pub fn stop_run(id: &str) -> bool {
    match running_list().lock().unwrap().iter().find(|(x, _)| x == id) {
        Some((_, r)) => {
            r.flag.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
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
    /// Models issue 190: a switched-off limit is said as what it now allows, never by its "Don't ..." name.
    #[test]
    fn switched_off_limits_say_what_is_allowed() {
        let cfg = serde_json::json!({ "hands": { "limits": { "sendOut": false, "passwords": false } } });
        let line = super::limits_line(&cfg, "the user");
        assert_eq!(line, " The user switched off limits, so these are allowed: sending things out: forms, messages and posts; typing into password fields.");
        assert!(!line.contains("Don't") && !line.contains("Never"));
    }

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

    #[test]
    fn commands_go_offline_by_the_settings() {
        assert!(!command_net_off(&json!({})));
        assert!(command_net_off(&json!({ "noInternet": { "on": true } })));
        assert!(command_net_off(&json!({ "hands": { "strictOffline": true } })));
        assert!(!command_net_off(&json!({ "hands": { "strictOffline": true }, "webSearch": true })));
        assert!(command_net_off(&json!({ "hands": { "strictOffline": true }, "webSearch": true, "noInternet": { "on": true } })));
    }

    #[test]
    fn the_sandbox_way_follows_the_system() {
        let none = std::collections::BTreeMap::new();
        let yes = |_: &str, _: &[&str]| true;
        let no = |_: &str, _: &[&str]| false;
        let old = |_: &str, a: &[&str]| a[0] == "-rn";
        assert_eq!(offline_way("linux", &none, &yes), "unshare-c");
        assert_eq!(offline_way("linux", &none, &old), "unshare");
        assert_eq!(offline_way("linux", &none, &no), "");
        assert_eq!(offline_way("darwin", &none, &yes), "sandbox-exec");
        assert_eq!(offline_way("darwin", &none, &no), "");
        assert_eq!(offline_way("win32", &none, &no), "appcontainer");
        let off: std::collections::BTreeMap<String, String> = [("BOB_NO_SANDBOX".to_string(), "1".to_string())].into();
        assert_eq!(offline_way("linux", &off, &yes), "");
    }

    #[test]
    fn the_command_is_wrapped_in_the_sandbox() {
        let a = vec!["x".to_string()];
        assert_eq!(offline_plan("git", &a, "unshare-c", "", "/w"), Some(("unshare".into(), vec!["--map-current-user".into(), "-n".into(), "--".into(), "git".into(), "x".into()])));
        assert_eq!(offline_plan("git", &a, "unshare", "", "/w").unwrap().1[..2], ["-rn".to_string(), "--".to_string()]);
        assert_eq!(offline_plan("git", &a, "sandbox-exec", "", "/w").unwrap().1[1], MAC_NO_NET);
        assert_eq!(offline_plan("git", &a, "appcontainer", r"C:\d\bob-offline.exe", r"C:\w"), Some((r"C:\d\bob-offline.exe".into(), vec!["run".into(), r"C:\w".into(), "--".into(), "git".into(), "x".into()])));
        assert_eq!(offline_plan("git", &a, "appcontainer", "", "/w"), None);
        assert_eq!(offline_plan("git", &a, "", "", "/w"), None);
    }
}
