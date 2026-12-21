use super::*;
use std::io::Cursor;

/// A stand-in for the agents' programs: each start gets the next scripted answer (its output lines and exit code)
/// and is written down with what it was given.
#[derive(Default)]
struct Fake {
    answers: Mutex<Vec<(Vec<String>, i32)>>,
    calls: Mutex<Vec<(String, Vec<String>, PathBuf, BTreeMap<String, String>)>>,
    input: Arc<Mutex<Vec<String>>>,
}

struct Into(Arc<Mutex<Vec<String>>>, Vec<u8>);
impl Write for Into {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.1.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Drop for Into {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(String::from_utf8_lossy(&self.1).into_owned());
    }
}

impl Spawn for Fake {
    fn start(&self, file: &str, args: &[String], cwd: &Path, env: &BTreeMap<String, String>, _verbatim: bool) -> Result<Started, String> {
        self.calls.lock().unwrap().push((file.into(), args.to_vec(), cwd.into(), env.clone()));
        let (lines, code) = self.answers.lock().unwrap().remove(0);
        Ok(Started {
            stdin: Some(Box::new(Into(self.input.clone(), vec![]))),
            stdout: Box::new(Cursor::new(lines.join("\n").into_bytes())),
            stderr: Box::new(Cursor::new(Vec::new())),
            wait: Box::new(move || code),
            kill: Arc::new(|| {}),
        })
    }
}

struct Home {
    root: PathBuf,
    agents: Arc<Agents>,
    fake: Arc<Fake>,
    events: Arc<Mutex<Vec<Value>>>,
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str) -> Home {
    let root = std::env::temp_dir().join(format!("ls-agents-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(root.join("work")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    // The PATH is split the way the computer the tests run on splits it (a Windows temp folder has a drive letter), so
    // the fake machine is that kind of system, with its programs named as there.
    let win = cfg!(windows);
    for p in ["claude", "codex"] {
        std::fs::write(bin.join(if win { format!("{p}.exe") } else { p.to_string() }), "").unwrap();
    }
    let mut m = Machine::test();
    m.platform = if win { "win32" } else { "linux" }.into();
    m.env.insert("PATH".into(), js::ps(&bin));
    m.home_dir = root.join("user");
    let fake = Arc::new(Fake::default());
    let events = Arc::new(Mutex::new(vec![]));
    let ev = events.clone();
    let data = root.join("data");
    let logbook = js::ps(&root.join("logbook.md"));
    let agents = Agents::new(data, m, fake.clone(), Box::new(move || json!({ "port": 7781, "logbook": logbook })), Box::new(move |e| ev.lock().unwrap().push(e)));
    Home { root, agents, fake, events }
}

fn add(h: &Home, kind: &str, name: &str) -> String {
    let a = h.agents.add(&json!({ "kind": kind, "name": name, "folder": js::ps(&h.root.join("work")) })).unwrap();
    js::string(a.get("id"))
}

fn on(h: &Home) {
    h.agents.set_settings(&json!({ "on": true }));
}

#[test]
fn a_claude_run_is_read_as_it_goes_and_ends_done() {
    let h = home("claude");
    let id = add(&h, "claude", "Site Fixer");
    on(&h);
    h.fake.answers.lock().unwrap().push((
        vec![
            r#"{"type":"system","session_id":"s-1"}"#.into(),
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Looking at it"},{"type":"tool_use","name":"Edit"}]}}"#.into(),
            r#"{"type":"result","result":"Fixed the header.","is_error":false}"#.into(),
        ],
        0,
    ));
    h.agents.ask(&id, "  fix the header  ", 0, "").unwrap();
    let a = h.agents.wait(&id, Duration::from_secs(10)).unwrap();
    assert_eq!(a["state"], "done");
    assert_eq!(a["said"], "Fixed the header.");
    assert_eq!(a["session"], "s-1");
    assert_eq!(a["name"], "site-fixer");
    let log: Vec<String> = a["log"].as_array().unwrap().iter().map(|l| js::string(Some(l))).collect();
    assert_eq!(log, vec!["— You ask: fix the header", "Looking at it", "→ uses Edit"]);
    let calls = h.fake.calls.lock().unwrap();
    let (file, args, cwd, env) = &calls[0];
    assert!(file.trim_end_matches(".exe").ends_with("claude"), "{file}");
    assert_eq!(args, &["-p", "--output-format", "stream-json", "--verbose"]);
    assert_eq!(cwd, &h.root.join("work"));
    assert_eq!(env["BOB_AGENT_NAME"], "site-fixer");
    assert_eq!(env["BOB_AGENTS_URL"], "http://127.0.0.1:7781/api/coding-agents/ask");
    assert_eq!(env["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"], "1", "no data out");
    assert_eq!(h.fake.input.lock().unwrap()[0], "fix the header");
    drop(calls);
    // Saved as Node saves it, and the window heard each change.
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.root.join("data").join("coding-agents.json")).unwrap()).unwrap();
    assert_eq!(saved["agents"][0]["state"], "done");
    assert!(h.events.lock().unwrap().iter().any(|e| e["type"] == "coding-agents" && e["agent"]["state"] == "working"));
    // The next run picks up its own session, with no "earlier you said".
    h.fake.answers.lock().unwrap().push((vec![r#"{"type":"result","result":"Should I also fix the footer?"}"#.into()], 0));
    h.agents.ask(&id, "and the rest", 0, "").unwrap();
    let a = h.agents.wait(&id, Duration::from_secs(10)).unwrap();
    assert_eq!(a["state"], "needs-you");
    assert_eq!(a["why"], "It asked you something.");
    let calls = h.fake.calls.lock().unwrap();
    assert_eq!(calls[1].1, ["-p", "--output-format", "stream-json", "--verbose", "--resume", "s-1"]);
    assert_eq!(h.fake.input.lock().unwrap()[1], "and the rest");
}

#[test]
fn when_done_the_work_passes_on_with_codex_kept_quiet() {
    let h = home("chain");
    let a = add(&h, "claude", "writer");
    let b = add(&h, "codex", "checker");
    on(&h);
    h.agents.change(&a, &json!({ "then": "checker" })).unwrap();
    assert_eq!(h.agents.change(&a, &json!({ "then": a })), Err("It can't pass work to itself.".into()));
    h.fake.answers.lock().unwrap().push((vec![r#"{"type":"result","result":"Wrote it."}"#.into()], 0));
    h.fake.answers.lock().unwrap().push((vec![r#"{"thread_id":"t-9"}"#.into(), r#"{"type":"item.completed","item":{"type":"agent_message","text":"Looks right."}}"#.into()], 0));
    h.agents.ask(&a, "write the page", 0, "").unwrap();
    h.agents.wait(&a, Duration::from_secs(10)).unwrap();
    // The hand-on starts from the first run's own thread; wait until it has started and ended.
    let mut done = Value::Null;
    for _ in 0..200 {
        done = h.agents.wait(&b, Duration::from_secs(10)).unwrap();
        if done["state"] == "done" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(done["state"], "done");
    assert_eq!(done["said"], "Looks right.");
    assert_eq!(done["why"], "", "a finished run clears why, as in Bob");
    assert!(done["log"].as_array().unwrap().iter().any(|l| js::string(Some(l)).contains("writer")), "the hand-on shows in its log");
    let calls = h.fake.calls.lock().unwrap();
    assert_eq!(calls[1].1[..6], CODEX_QUIET_ARGS.map(String::from));
    assert_eq!(calls[1].1[6..], ["exec", "--json", "--skip-git-repo-check", "--sandbox", "read-only", "-"]);
    let task = &h.fake.input.lock().unwrap()[1];
    assert!(task.starts_with("writer (Claude Code, working in "));
    assert!(task.contains("What writer said:\nWrote it.") && task.ends_with("Your part: Check its work and carry on from there."));
}

#[test]
fn runs_are_refused_with_plain_reasons() {
    let h = home("refuse");
    let id = add(&h, "claude", "one");
    assert_eq!(h.agents.ask(&id, "x", 0, ""), Err("Coding agents are off. Turn them on in Settings, Other apps.".into()));
    on(&h);
    assert_eq!(h.agents.ask(&id, "   ", 0, ""), Err("Say what it should do.".into()));
    assert_eq!(h.agents.ask("nobody", "x", 0, ""), Err("No such agent.".into()));
    let g = add(&h, "gemini", "two");
    assert_eq!(h.agents.ask(&g, "x", 0, ""), Err("Gemini CLI isn't on this computer (Lightsmith looked for \"gemini\" on the PATH).".into()));
    assert_eq!(h.agents.add(&json!({ "kind": "nope", "folder": "/x" })).unwrap_err(), "Pick which program.");
    assert_eq!(h.agents.add(&json!({ "kind": "claude", "folder": "relative" })).unwrap_err(), "Pick the project folder it works in.");
    // A name already taken gets a number.
    let again = h.agents.add(&json!({ "kind": "claude", "name": "one", "folder": js::ps(&h.root.join("work")) })).unwrap();
    assert!(again["name"].as_str().unwrap().starts_with("one-"));
    // Only a run Lightsmith started may ask another agent.
    assert_eq!(h.agents.ask_from_agent(&json!({ "token": "made-up", "to": "one", "text": "hi" })).0, 403);
    assert!(h.agents.remove(&id));
    assert!(!h.agents.remove(&id));
}

#[test]
fn claude_code_hooks_go_in_and_out_and_report_sessions() {
    let h = home("hooks");
    let file = h.root.join("user").join(".claude").join("settings.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"say done"}]}]}}"#).unwrap();
    let key = h.agents.new_hook_key();
    let backup = connect_hooks(&file, 7781, &key).unwrap();
    assert!(Path::new(&backup).exists());
    assert!(crate::rooms::hooks_connected(&file));
    let d: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(d["model"], "x");
    assert_eq!(d["hooks"]["Stop"][0]["hooks"][0]["command"], "say done", "your own hook stays");
    assert!(d["hooks"]["Stop"][1]["hooks"][0]["command"].as_str().unwrap().contains("X-Bob-Hook: bobhook_"));
    // The key works only while Claude Code status is on.
    assert!(!h.agents.hook_ok(&key));
    h.agents.st.lock().unwrap().store["claudeStatus"] = json!(true);
    assert!(h.agents.hook_ok(&key) && !h.agents.hook_ok("bobhook_wrong") && !h.agents.hook_ok(""));
    h.agents.hook(&json!({ "session_id": "abc", "hook_event_name": "Notification", "cwd": "/work/site", "message": "Allow Bash?" }));
    let v = h.agents.view();
    assert_eq!(v["outside"][0]["name"], "Claude Code in site");
    assert_eq!(v["outside"][0]["stateWords"], "needs you");
    assert_eq!(v["needsYou"], 1);
    h.agents.hook(&json!({ "session_id": "abc", "hook_event_name": "SessionEnd" }));
    assert_eq!(h.agents.view()["outside"], json!([]));
    disconnect_hooks(&file);
    assert!(!crate::rooms::hooks_connected(&file));
    let d: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(d["hooks"], json!({ "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }] }));
}

#[test]
fn readers_and_plans_match_bob() {
    let mut r = RunNotes::default();
    assert_eq!(read_line("codex-json", r#"{"type":"item.completed","item":{"type":"command_execution","command":"cargo test"}}"#, &mut r), "→ runs cargo test");
    assert_eq!(read_line("codex-json", r#"{"type":"turn.failed","error":{"message":"quota"}}"#, &mut r), "quota");
    assert_eq!(end_state(&r, 0, false), ("failed", "quota".to_string()));
    let mut r = RunNotes::default();
    read_line("claude-json", r#"{"type":"result","result":"x","permission_denials":[{"tool_name":"Write"},{"tool_name":"Write"}]}"#, &mut r);
    assert_eq!(end_state(&r, 0, false).1, "It wanted to use Write and wasn't allowed. Turn on \"May change files\" for it, or tell it another way.");
    assert_eq!(end_state(&r, 0, true).0, "stopped");
    assert_eq!(read_line("text", "plain words\r", &mut r), "plain words");
    assert!(ends_on_question("Done.\nWant me to push it"));
    assert!(ends_on_question("Should I? Yes.\nDone."), "Bob reads \"should I\" anywhere in the last lines as a question");
    assert!(!ends_on_question("Fixed it.\nAll tests pass."));
    let args = vec!["-p".to_string()];
    assert_eq!(launch_plan("C:\\npm\\claude.cmd", &args, true, "cmd.exe").unwrap(), ("cmd.exe".to_string(), vec!["/d".into(), "/s".into(), "/c".into(), "\"C:\\npm\\claude.cmd -p\"".into()], true));
    assert!(launch_plan("C:\\npm\\claude.cmd", &["a&b".to_string()], true, "cmd.exe").is_err());
    assert_eq!(launch_plan("/usr/bin/claude", &args, false, "").unwrap().0, "/usr/bin/claude");
    assert_eq!(account_env(kind("opencode").unwrap(), "/acc", false)["XDG_DATA_HOME"], js::ps(&Path::new("/acc").join("data")));
    assert_eq!(account_env(kind("gemini").unwrap(), "/acc", true)["USERPROFILE"], "/acc");
}
