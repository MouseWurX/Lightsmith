// The Run Hand as tools (hands.js run_command, run_recipe, runCheck, runCard and runApproved; hands-run.js
// runCommand, launchPlan, safeEnv and killTree; verify.js afterTool for the two): one program or script run in a
// folder, with no shell, after its card. Its output goes to the chat as it comes (run-start, run-output, run-end), a
// line goes in the run log (hands-runs.json), and Stop or the time limit stops the program and everything it started.
//
// checkCommand (what is never run, what may not be sent out, the secret files, Bob's own settings) is hands.rs
// check_command, shared with Settings' connected apps. Refused by name: commands without internet (Strict offline
// commands, No internet: they need the computer's sandbox, which tests can't run), and a program that can't start for
// a reason other than not being there or not being allowed to run (Node's words name the system's code).

use super::{jsre, unsupported, Built, Env};
use crate::hands::{self, CmdOk, Cx};
use crate::js;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The tools this module runs.
pub fn is_run_tool(name: &str) -> bool {
    matches!(name, "run_command" | "run_recipe")
}

const MAX_OUT: usize = 400_000;

fn os_key(env: &Env) -> &'static str {
    match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

/// hands.js off(cfg, 'run'): the Hand's own words when it is off.
pub fn run_off(env: &Env) -> Option<String> {
    let os = os_key(env);
    (!hands::hand_on(&env.cfg, "run", os)).then(|| hands::hand_off_why(&env.cfg, "run", os))
}

/// hands.js writesFileOnly: a command that only writes a file (echo > x, Set-Content, python -c "open(...,'w')").
pub fn writes_file_only(cmd: &str, args: &[String]) -> bool {
    let prog = jsre::replace(r"\.exe$", "", &jsre::replace(r"^.*[\\/]", "", &cmd.to_lowercase(), ""), "");
    let line = std::iter::once(cmd.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
    if jsre::test(r"\b(Set-Content|Add-Content|Out-File)\b", "i", &line) && jsre::test(r"^(powershell|pwsh)$", "", &prog) {
        return true;
    }
    if jsre::test(r"^(cmd|powershell|pwsh|bash|sh|zsh)$", "", &prog) && jsre::test(r#"(^|[\s"'(;&])(echo|printf|cat|type|Write-Output)\b[^|]*?(^|[^0-9&>])>>?\s*[^\s&>]"#, "i", &line) {
        return true;
    }
    if jsre::test(r"^(echo|printf|tee)$", "", &prog) {
        return jsre::test(r"(^|\s)>>?\s*\S|^tee$", "", &if prog == "tee" { "tee".to_string() } else { args.join(" ") });
    }
    if jsre::test(r"^(python3?|py|node)$", "", &prog) && args.iter().any(|x| jsre::test(r"^-(c|e)$", "", x)) && jsre::test(r#"open\([^)]*,\s*['"][wax]b?\+?['"]|\.write_text\(|writeFileSync\("#, "", &line) {
        return true;
    }
    false
}

/// A command as runCheck reads a call: the program, its arguments and the folder, all as text.
#[derive(Debug, Clone)]
pub struct Cmd {
    pub cmd: String,
    pub args: Vec<String>,
    pub cwd: String,
}

fn text(v: Option<&Value>) -> String {
    v.filter(|x| js::truthy(Some(x))).map(|x| js::string(Some(x))).unwrap_or_default()
}

/// hands.js runCheck: the Hand on, not a file write, and checkCommand. Err is the reason Node throws.
pub fn run_check(env: &Env, m: &crate::Machine, args: &Value) -> Result<(Cmd, CmdOk), String> {
    if let Some(why) = run_off(env) {
        return Err(why);
    }
    let list: Vec<String> = js::concat_list(args.get("args").filter(|v| js::truthy(Some(v)))).iter().map(|x| js::string(Some(x))).collect();
    let a = Cmd { cmd: text(args.get("cmd")), args: list, cwd: text(args.get("cwd")) };
    // brain.tools.write_file is always there (the tool table holds every tool), so a file write is always refused.
    if writes_file_only(&a.cmd, &a.args) {
        return Err("Not run: this command only writes a file. Use write_file (path, content) to write one, or edit_file to change one. run_command is for running programs.".into());
    }
    let cx = Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() };
    let c = hands::check_command(&cx, &json!(a.cmd), &json!(a.args), &a.cwd)?;
    Ok((a, c))
}

/// hands.js runCard.
pub fn run_card(c: &CmdOk, cwd: &str, why: &str) -> Value {
    let why = if why.is_empty() { String::new() } else { format!(" ({})", js::slice(why, 200)) };
    json!({ "text": format!("Run this {}{why}. Output shows live, with a Stop button. Not as administrator.", c.kind), "command": c.line, "cwd": cwd })
}

/// The recipes saved in Settings (hands.js loadRecipes).
fn recipes(env: &Env) -> Vec<Value> {
    hands::recipes(&env.cfg)
}

fn recipe_named(env: &Env, name: &str) -> Option<Value> {
    recipes(env).into_iter().find(|r| js::string(r.get("name")).to_lowercase() == name.to_lowercase())
}

/// The OK card's group: Allow all covers the same program in the same folder, or the same recipe.
pub fn approval_group(name: &str, args: &Value) -> String {
    if name == "run_recipe" {
        return format!("recipe:{}", text(args.get("name")).to_lowercase());
    }
    format!("run:{}|{}", text(args.get("cmd")).to_lowercase(), text(args.get("cwd")).to_lowercase())
}

/// The tool's check: Some(card), None when it needs none (a recipe list), or the reason it can't go.
pub fn check(env: &Env, m: &crate::Machine, name: &str, args: &Value) -> Result<Option<Value>, String> {
    if name == "run_recipe" {
        if let Some(why) = run_off(env) {
            return Err(why);
        }
        if args.get("action") == Some(&json!("list")) {
            return Ok(None);
        }
        let want = match args.get("name") {
            None => "undefined".to_string(),
            Some(Value::Null) => "null".into(),
            v => js::string(v),
        };
        let Some(r) = recipe_named(env, &text(args.get("name"))) else {
            let saved: Vec<String> = recipes(env).iter().map(|x| js::string(x.get("name"))).collect();
            return Err(format!("No recipe called \"{want}\". Saved: {}.", if saved.is_empty() { "none yet".to_string() } else { saved.join(", ") }));
        };
        let (a, c) = run_check(env, m, &r)?;
        let _ = a;
        return Ok(Some(run_card(&c, &js::string(r.get("cwd")), &format!("recipe \"{}\"", js::string(r.get("name"))))));
    }
    let (a, c) = run_check(env, m, args)?;
    Ok(Some(run_card(&c, &a.cwd, &text(args.get("why")))))
}

/// hands-run.js safeEnv: Bob's environment less anything that looks like a key, token or password.
pub fn safe_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter().filter(|(k, _)| !jsre::test(r"(KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD_|CREDENTIAL|AUTH)", "i", k) || jsre::test(r"^(PATH|PATHEXT|PWD|OLDPWD)$", "i", k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// hands-run.js launchPlan: how to start it without a shell. The program, its arguments, and the argument line handed
/// over as written (a .bat or .cmd file on Windows, through cmd /d /s /c).
pub fn launch_plan(cmd: &str, args: &[String], os: super::Os, env: &BTreeMap<String, String>) -> (String, Vec<String>, Option<String>) {
    let win = os == super::Os::Win;
    // Windows: mkdir, dir, type, start and the rest are part of cmd.exe, not programs, so without a shell they "don't
    // exist" (Bob's Dec 4 bug: "couldn't find mkdir" on Qwen 4). They run through cmd /d /s /c like a .bat file.
    if win && is_cmd_builtin(cmd) {
        return through_cmd(cmd, args, env);
    }
    let ext = super::hands_files::extname_of(cmd).to_lowercase();
    let with = |file: &str, pre: &[&str]| -> (String, Vec<String>, Option<String>) { (file.to_string(), pre.iter().map(|s| s.to_string()).chain(std::iter::once(cmd.to_string())).chain(args.iter().cloned()).collect(), None) };
    match ext.as_str() {
        ".ps1" => with(if win { "powershell.exe" } else { "pwsh" }, &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]),
        ".py" => with(if win { "python" } else { "python3" }, &[]),
        // Node runs these with its own program; Lightsmith has none of its own, so the node on the PATH.
        ".js" | ".mjs" | ".cjs" => with("node", &[]),
        ".sh" => with("bash", &[]),
        ".bat" | ".cmd" if win => through_cmd(cmd, args, env),
        _ => (cmd.to_string(), args.to_vec(), None),
    }
}

/// cmd.exe's own commands (no program file of their own on Windows).
const CMD_BUILTINS: &[&str] = &["assoc", "call", "cd", "chdir", "cls", "copy", "date", "del", "dir", "echo", "erase", "ftype", "md", "mkdir", "mklink", "move", "path", "popd", "pushd", "rd", "ren", "rename", "rmdir", "set", "start", "time", "title", "type", "ver", "vol"];

/// A bare name (no folder, no extension) that is one of cmd.exe's own commands.
pub fn is_cmd_builtin(cmd: &str) -> bool {
    !cmd.contains(['/', '\\', '.']) && CMD_BUILTINS.contains(&cmd.to_ascii_lowercase().as_str())
}

/// Runs it through cmd /d /s /c "...", each argument quoted when it holds a space (a .bat or .cmd file, a built-in).
fn through_cmd(cmd: &str, args: &[String], env: &BTreeMap<String, String>) -> (String, Vec<String>, Option<String>) {
    let q = |s: &str| if s.is_empty() || s.chars().any(char::is_whitespace) { format!("\"{s}\"") } else { s.to_string() };
    let inner = std::iter::once(cmd.to_string()).chain(args.iter().cloned()).map(|s| q(&s)).collect::<Vec<_>>().join(" ");
    let comspec = env.get("ComSpec").cloned().unwrap_or_else(|| "cmd.exe".into());
    (comspec, Vec::new(), Some(format!("/d /s /c \"{inner}\"")))
}

/// Windows: a bare name found on the PATH the way cmd.exe finds it (each folder in order, each PATHEXT ending), so
/// `npm` and `npx` (npm.cmd, npx.cmd) start as their .cmd files instead of failing as programs that aren't there.
pub fn find_on_path(cmd: &str, env: &BTreeMap<String, String>, is_file: &dyn Fn(&Path) -> bool) -> Option<String> {
    if cmd.contains(['/', '\\']) || !super::hands_files::extname_of(cmd).is_empty() {
        return None;
    }
    let get = |k: &str| env.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone());
    let exts = get("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    for dir in get("PATH").unwrap_or_default().split(';').filter(|d| !d.trim().is_empty()) {
        for e in exts.split(';').filter(|e| !e.is_empty()) {
            let p = Path::new(dir.trim().trim_matches('"')).join(format!("{cmd}{}", e.to_ascii_lowercase()));
            if is_file(&p) {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// What a run left: hands-run.js runCommand's { code, out, killed, why }.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunOut {
    pub code: Option<i32>,
    pub out: String,
    pub killed: String,
    pub why: String,
}

/// Escape codes taken out of the output (hands-run.js ANSI).
fn strip_ansi(t: &str) -> String {
    jsre::replace(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07", "g", t, "")
}

/// Kills a program and everything it started (platform.js killTree): its whole group off Windows, taskkill /T there.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: kill(2) on the program's own group (it leads it: process_group(0) at its start); no memory is shared.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).creation_flags(0x0800_0000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
}

/// hands-run.js runCommand: runs it with no shell and no input, the output going to `on_output` as it comes (escape
/// codes out), stopped by `stopped` or after `timeout`. Never fails for the program's own failure.
pub fn run_command(a: &Cmd, os: super::Os, env: &BTreeMap<String, String>, timeout: Duration, stopped: &dyn Fn() -> bool, on_output: &mut dyn FnMut(&str)) -> Built<RunOut> {
    let full = if js::is_abs(&a.cmd) || !jsre::test(r"[\\/]", "", &a.cmd) { a.cmd.clone() } else { js::ps(&js::resolve(&Path::new(&a.cwd).join(&a.cmd))) };
    let full = if os == super::Os::Win { find_on_path(&full, env, &|p| p.is_file()).unwrap_or(full) } else { full };
    let (file, args, line) = launch_plan(&full, &a.args, os, env);
    let mut c = Command::new(&file);
    c.args(&args).env_clear().envs(safe_env(env)).current_dir(&a.cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
        if let Some(l) = &line {
            c.raw_arg(l);
        }
    }
    #[cfg(not(windows))]
    let _ = line;
    let mut kid = match c.spawn() {
        Ok(k) => k,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RunOut { why: format!("Couldn't find the program {}.", a.cmd), ..Default::default() }),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Ok(RunOut { why: crate::runner::spawn_words(&file, &e), ..Default::default() }),
        Err(_) => return unsupported("a program that couldn't start for a reason of the system's own (Node's words name its code)"),
    };
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let outs: [Option<Box<dyn Read + Send>>; 2] = [kid.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), kid.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)];
    let mut readers = Vec::new();
    for mut r in outs.into_iter().flatten() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            let mut buf = [0u8; 64 * 1024];
            // A piece cut inside a character keeps its start for the next one, as setEncoding('utf8') does.
            let mut held: Vec<u8> = Vec::new();
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                held.extend_from_slice(&buf[..n]);
                let cut = match std::str::from_utf8(&held) {
                    Ok(_) => held.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => held.len(),
                };
                let piece: Vec<u8> = held.drain(..cut).collect();
                if !piece.is_empty() && tx.send(piece).is_err() {
                    return;
                }
            }
            if !held.is_empty() {
                let _ = tx.send(held);
            }
        }));
    }
    drop(tx);
    let began = Instant::now();
    let mut res = RunOut::default();
    let mut code: Option<Option<i32>> = None;
    loop {
        if res.killed.is_empty() {
            let why = if stopped() {
                "stopped"
            } else if began.elapsed() >= timeout.max(Duration::from_millis(1000)) {
                "timeout"
            } else {
                ""
            };
            if !why.is_empty() {
                res.killed = why.into();
                kill_tree(&mut kid);
            }
        }
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(b) => {
                let t = strip_ansi(&String::from_utf8_lossy(&b));
                res.out.push_str(&t);
                if js::len16(&res.out) > MAX_OUT {
                    let u: Vec<u16> = res.out.encode_utf16().collect();
                    res.out = format!("[...earlier output cut...]\n{}", String::from_utf16_lossy(&u[u.len() - MAX_OUT..]));
                }
                on_output(&t);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if code.is_none() {
                    if let Ok(Some(st)) = kid.try_wait() {
                        code = Some(st.code());
                        // A program it started may still hold the outputs open; once stopped, its own end is enough.
                        if !res.killed.is_empty() {
                            break;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let st = match code {
        Some(c) => c,
        None => kid.wait().ok().and_then(|s| s.code()),
    };
    if !res.killed.is_empty() {
        kill_tree(&mut kid);
    }
    res.code = st;
    Ok(res)
}

fn runs_file(env: &Env) -> std::path::PathBuf {
    Path::new(env.cfg.get("dataDir").and_then(Value::as_str).unwrap_or("")).join("hands-runs.json")
}

/// hands.js saveRun: the run log, newest last, the last 50 (a file that can't be written is passed over).
fn save_run(env: &Env, r: Value) {
    let mut all: Vec<Value> = std::fs::read_to_string(runs_file(env)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    all.push(r);
    let keep = &all[all.len().saturating_sub(50)..];
    // writeJsonAtomic (saveFile), so the run log is one of the turn's changes.
    let _ = super::run_tools::save(&runs_file(env), &super::hands_files::json_one(&Value::Array(keep.to_vec())));
}

/// hands-run.js commandNet: commands go without internet with No internet on, or Strict offline commands on and Web off.
fn command_net_off(cfg: &Value) -> bool {
    cfg.pointer("/noInternet/on") == Some(&Value::Bool(true)) || (cfg.pointer("/hands/strictOffline") == Some(&Value::Bool(true)) && cfg.get("webSearch") != Some(&Value::Bool(true)))
}

/// hands.js runApproved: checked again, run with the output going to the chat, written in the run log. The answer is
/// what Bob reads; Err is the reason Node throws (checked again and refused).
pub fn run_approved(env: &Env, m: &crate::Machine, a: &Cmd, id: &str, now: i64, emit: &mut dyn FnMut(Value), stopped: &dyn Fn() -> bool) -> Built<Result<String, String>> {
    let cx = Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() };
    let c = match hands::check_command(&cx, &json!(a.cmd), &json!(a.args), &a.cwd) {
        Ok(c) => c,
        Err(why) => return Ok(Err(why)),
    };
    if command_net_off(&env.cfg) {
        return unsupported("commands without internet (Strict offline commands or No internet: the computer's sandbox)");
    }
    emit(json!({ "type": "run-start", "runId": id, "line": c.line, "cwd": a.cwd }));
    let minutes = hands::settings(&env.cfg)["timeoutMin"].as_u64().unwrap_or(15);
    let res = run_command(a, env.os, &m.env, Duration::from_secs(minutes * 60), stopped, &mut |t| emit(emit_out(id, t)))?;
    emit(json!({ "type": "run-end", "runId": id, "code": res.code, "killed": res.killed, "why": res.why, "offline": false }));
    save_run(env, json!({ "id": id, "at": now, "line": c.line, "cwd": a.cwd, "code": res.code, "killed": res.killed, "why": res.why }));
    if !res.why.is_empty() {
        return Ok(Ok(format!("It didn't start: {}", res.why)));
    }
    let u: Vec<u16> = res.out.encode_utf16().collect();
    let tail = if u.len() > 6000 { format!("[...]\n{}", String::from_utf16_lossy(&u[u.len() - 6000..])) } else { res.out.clone() };
    let head = match res.killed.as_str() {
        "stopped" => "Stopped by the user.".to_string(),
        "timeout" => format!("Stopped: it ran past the {minutes}-minute limit."),
        _ => format!("Finished with exit code {}{}.", res.code.map(|c| c.to_string()).unwrap_or("null".into()), if res.code == Some(0) { " (success)" } else { "" }),
    };
    Ok(Ok(format!("{head}\nOutput (end):\n{}", if tail.is_empty() { "(no output)".to_string() } else { tail })))
}

fn emit_out(id: &str, t: &str) -> Value {
    json!({ "type": "run-output", "runId": id, "text": t })
}

/// run_recipe's list.
pub fn recipe_list(env: &Env) -> String {
    let all = recipes(env);
    if all.is_empty() {
        return "No recipes saved yet. The user can save one from a command card or in Settings, Hands.".into();
    }
    all.iter()
        .map(|r| {
            let args: Vec<String> = r.get("args").and_then(Value::as_array).into_iter().flatten().map(|x| js::string(Some(x))).collect();
            let line = std::iter::once(js::string(r.get("cmd"))).chain(args).collect::<Vec<_>>().join(" ");
            format!("{}: {line} (in {})", js::string(r.get("name")), js::string(r.get("cwd")))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The command a call runs once allowed: run_command's own, or the recipe's.
pub fn command_of(env: &Env, name: &str, args: &Value) -> Option<Cmd> {
    let src = if name == "run_recipe" { recipe_named(env, &text(args.get("name")))? } else { args.clone() };
    // runApproved gets the recipe as saved (its args as a list), or runCheck's cleaned call.
    let list: Vec<String> = js::concat_list(src.get("args").filter(|v| js::truthy(Some(v)))).iter().map(|x| js::string(Some(x))).collect();
    Some(Cmd { cmd: text(src.get("cmd")), args: list, cwd: text(src.get("cwd")) })
}

/// The tools' one-line summaries.
pub fn summary(name: &str, args: &Value) -> String {
    let undef = |v: Option<&Value>| match v {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".into(),
        v => js::string(v),
    };
    if name == "run_recipe" {
        let n = args.get("name").filter(|v| js::truthy(Some(v))).map(|v| format!(" {}", js::string(Some(v)))).unwrap_or_default();
        return format!("recipe: {}{n}", undef(args.get("action")));
    }
    let list: Vec<String> = js::concat_list(args.get("args").filter(|v| js::truthy(Some(v)))).iter().map(|x| js::string(Some(x))).collect();
    js::slice(&format!("run: {} {}", undef(args.get("cmd")), list.join(" ")), 120)
}

/// verify.js expectedOutputs: files and folders a command was told to make.
fn expected_outputs(args: &Value) -> Vec<String> {
    let cmd = jsre::replace(r"\.(?:exe|cmd|bat)$", "", &text(args.get("cmd")).rsplit(['\\', '/']).next().unwrap_or("").to_lowercase(), "");
    let list: Vec<String> = args.get("args").and_then(Value::as_array).into_iter().flatten().map(|a| js::string(Some(a))).collect();
    let cwd = text(args.get("cwd"));
    let mut out: Vec<String> = Vec::new();
    let add = |p: &str, out: &mut Vec<String>| {
        let p = jsre::replace(r#"^["']|["']$"#, "g", js::trim(p), "");
        if p.is_empty() || p == "-" || jsre::test(r"[$%*?<>|]|^\/dev\/", "", &p) || jsre::test(r"^(?:nul|con)$", "i", &p) || jsre::test(r"^[a-z]+:\/\/", "i", &p) {
            return;
        }
        out.push(if js::is_abs(&p) || jsre::test(r"^[A-Za-z]:[\\/]", "", &p) { p } else { js::ps(&js::resolve(&Path::new(if cwd.is_empty() { "." } else { &cwd }).join(&p))) });
    };
    const OUT_SHORT: &[&str] = &["curl", "gcc", "g++", "clang", "clang++", "cc", "pandoc", "go", "rustc", "javac", "tsc", "yt-dlp", "wget"];
    let mut i = 0;
    while i < list.len() {
        let a = &list[i];
        if let Some(eq) = jsre::first(r"^(?:--output|--out|--outfile|--out-file|--output-file|--output-path|--outdir|--out-dir|--output-dir)=(.+)$", "i", a) {
            add(&eq[1].clone().map(|x| x.1).unwrap_or_default(), &mut out);
        } else if jsre::test(r"^(?:--output|--out|--outfile|--out-file|--output-file|--output-path|-outfile|-out|-OutFile|--outdir|--out-dir|--output-dir)$", "i", a) || (a == "-o" && OUT_SHORT.contains(&cmd.as_str()) && cmd != "wget") || (a == "-O" && cmd == "wget") {
            i += 1;
            add(list.get(i).map(String::as_str).unwrap_or("undefined"), &mut out);
        }
        i += 1;
    }
    if cmd == "mkdir" || cmd == "md" {
        for a in list.iter().filter(|a| !a.starts_with('-')) {
            add(a, &mut out);
        }
    }
    if cmd == "git" && list.first().is_some_and(|x| x == "clone") {
        let rest: Vec<&String> = list[1..].iter().filter(|a| !a.starts_with('-')).collect();
        if rest.len() == 2 {
            add(rest[1], &mut out);
        }
    }
    if cwd.is_empty() {
        out.retain(|p| js::is_abs(p) || jsre::test(r"^[A-Za-z]:[\\/]", "", p));
    }
    out
}

/// What verify.js afterTool makes of a run: whether it worked, the words that replace the answer, why it didn't
/// (the "didn't work" line reads it), and whether the person stopped it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Checked {
    pub ok: bool,
    pub text: Option<String>,
    pub why: Option<String>,
    pub stopped: bool,
}

/// verify.js plainWhy.
fn plain_why(text: &str) -> String {
    let s = jsre::replace(r"^Error:\s*", "", text, "");
    let s = jsre::replace(r"\s*\((?:[^()]*\b(?:Bob|Tell|tell|don'?t|Do not|do not|Use app_look|Report)\b[^()]*)\)", "g", &s, "");
    js::slice(js::trim(&jsre::replace(r"\s+", "g", &s, " ")), 200)
}

/// verify.js afterTool for the Run Hand.
pub fn after(name: &str, args: &Value, s: &str) -> Checked {
    let fail = |why: String| Checked { ok: false, why: Some(why), ..Default::default() };
    if jsre::test(r"^It didn'?t start", "", s) {
        let w = plain_why(&jsre::replace(r"^It didn'?t start:\s*", "", s, ""));
        return fail(if w.is_empty() { "it didn't start".into() } else { w });
    }
    if jsre::test(r"^Stopped by the user", "", s) {
        return Checked { ok: true, why: Some("stopped by the user".into()), stopped: true, ..Default::default() };
    }
    if jsre::test(r"^Stopped: it ran past", "", s) {
        return fail("it ran too long and was stopped".into());
    }
    let code = jsre::first(r"^Finished with exit code (-?\d+)", "m", s).and_then(|m| m[1].clone()).map(|x| x.1);
    if let Some(c) = code.as_deref().filter(|c| js::str_number(c) != 0.0) {
        return fail(format!("it finished with exit code {c} (that usually means it failed)"));
    }
    if name == "run_command" {
        let missing: Vec<String> = expected_outputs(args).into_iter().filter(|f| !Path::new(f).exists()).collect();
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|f| f.rsplit(['/', '\\']).next().unwrap_or("").to_string()).collect();
            return Checked {
                ok: false,
                text: Some(format!("{s}\n(Checked by the app: the command finished, but {} {} there, so it didn't do what it was asked. Don't say it did.)", missing.join(", "), if missing.len() == 1 { "isn't" } else { "aren't" })),
                why: Some(format!("it finished, but {} isn't there", names.join(", "))),
                stopped: false,
            };
        }
    }
    Checked { ok: true, why: Some(if code.is_some() { "exit code 0" } else { "ran" }.into()), ..Default::default() }
}

/// hands-settings.js todayOn: may a command card offer "Allow this here for today"?
pub fn today_on(cfg: &Value) -> bool {
    let h = hands::settings(cfg);
    h["enabled"] == true && h["today"] == true && h["held"] != true
}

/// todayKey: one exact command in one folder.
pub fn today_key(command: &str, cwd: &str) -> String {
    format!("{cwd}\n{command}")
}

/// endOfDay: midnight on the computer's clock after `now`.
pub fn end_of_day(m: &crate::Machine, now: i64) -> i64 {
    let off = (m.local_offset)(now) * 60_000;
    ((now + off).div_euclid(86_400_000) + 1) * 86_400_000 - off
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_writes_are_sent_to_write_file() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(writes_file_only("echo", &a(&["hi", ">", "x.txt"])));
        assert!(writes_file_only("C:\\Windows\\System32\\cmd.exe", &a(&["/c", "echo hi > x.txt"])));
        assert!(writes_file_only("python3", &a(&["-c", "open('x.txt','w').write('hi')"])));
        assert!(!writes_file_only("npm", &a(&["test"])));
        assert!(!writes_file_only("echo", &a(&["hi"])));
    }

    #[test]
    fn expected_outputs_read_the_arguments() {
        let got = expected_outputs(&json!({ "cmd": "gcc.exe", "args": ["-o", "app", "main.c"], "cwd": "/w" }));
        assert_eq!(got, vec![js::ps(&js::resolve(Path::new("/w/app")))]);
        assert_eq!(expected_outputs(&json!({ "cmd": "mkdir", "args": ["-p", "a"], "cwd": "" })), Vec::<String>::new());
    }

    #[test]
    fn secrets_stay_out_of_the_environment() {
        let env: BTreeMap<String, String> = [("PATH", "/bin"), ("API_KEY", "made-up"), ("HOME", "/h"), ("PWD", "/w")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let kept: Vec<String> = safe_env(&env).into_keys().collect();
        assert_eq!(kept, vec!["HOME", "PATH", "PWD"]);
    }

    /// Stop ends the program and what it started, and the run says so; a program that runs past its time is stopped
    /// as "timeout". The fake program is a small shell script in a temp folder.
    #[cfg(unix)]
    #[test]
    fn stop_and_the_time_limit_end_the_whole_program() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ls-run-stop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prog = dir.join("slow");
        // It starts a child of its own that would outlive it, then waits.
        std::fs::write(&prog, "#!/bin/sh\nprintf 'started\\n'\nsleep 30 &\nwait\n").unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        let a = Cmd { cmd: js::ps(&prog), args: Vec::new(), cwd: js::ps(&dir) };
        let env: BTreeMap<String, String> = [("PATH".to_string(), "/usr/bin:/bin".to_string())].into_iter().collect();
        let seen = std::sync::atomic::AtomicBool::new(false);
        let began = Instant::now();
        let res = run_command(&a, super::super::Os::Linux, &env, Duration::from_secs(600), &|| seen.load(std::sync::atomic::Ordering::SeqCst), &mut |t| {
            if t.contains("started") {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        })
        .unwrap();
        assert_eq!((res.killed.as_str(), res.code, res.out.as_str()), ("stopped", None, "started\n"));
        assert!(began.elapsed() < Duration::from_secs(10), "stopped at once, the sleeping child too");
        let res = run_command(&a, super::super::Os::Linux, &env, Duration::from_millis(200), &|| false, &mut |_| {}).unwrap();
        assert_eq!(res.killed, "timeout");
        assert!(began.elapsed() < Duration::from_secs(20));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_of_day_is_local_midnight() {
        let m = crate::Machine { local_offset: |_| 60, ..crate::Machine::test() };
        // 23:30 UTC is 00:30 the next day an hour ahead: that day ends at 23:00 UTC.
        assert_eq!(end_of_day(&m, 1_700_004_600_000 - 1_700_004_600_000 % 86_400_000 + 23 * 3_600_000 + 1_800_000), 1_700_004_600_000 - 1_700_004_600_000 % 86_400_000 + 86_400_000 + 23 * 3_600_000);
    }

    /// Bob's Dec 4 bug ("couldn't find mkdir"): cmd.exe's own commands run through cmd on Windows, and only there.
    #[test]
    fn windows_builtins_run_through_cmd() {
        let env: BTreeMap<String, String> = [("ComSpec".to_string(), "C:\\Windows\\System32\\cmd.exe".to_string())].into();
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(launch_plan("mkdir", &a(&["C:\\Users\\me\\New folder"]), super::super::Os::Win, &env), ("C:\\Windows\\System32\\cmd.exe".into(), vec![], Some("/d /s /c \"mkdir \"C:\\Users\\me\\New folder\"\"".into())));
        assert_eq!(launch_plan("MD", &a(&["x"]), super::super::Os::Win, &env).2, Some("/d /s /c \"MD x\"".into()));
        assert_eq!(launch_plan("mkdir", &a(&["x"]), super::super::Os::Linux, &env), ("mkdir".into(), a(&["x"]), None));
        assert!(!is_cmd_builtin("C:\\tools\\mkdir.exe") && !is_cmd_builtin("git"));
    }

    /// npm and npx are .cmd files on Windows: found on the PATH as cmd.exe finds them, then run through cmd.
    #[test]
    fn a_cmd_shim_on_the_path_is_found() {
        let env: BTreeMap<String, String> = [("Path".to_string(), "C:\\a;C:\\node".to_string()), ("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string())].into();
        let here = |p: &Path| p == Path::new("C:\\node").join("npm.cmd");
        assert_eq!(find_on_path("npm", &env, &here), Some(Path::new("C:\\node").join("npm.cmd").to_string_lossy().into_owned()));
        assert_eq!(find_on_path("git", &env, &here), None);
        assert_eq!(find_on_path("npm.cmd", &env, &here), None, "a name with its ending is left as written");
    }
}
