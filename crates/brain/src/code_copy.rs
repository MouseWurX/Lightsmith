//! "Work on repositories": Make the code copy (POST /api/self-work/copy; Bob's server.js route and self-work.js
//! makeCodeCopy). Clones one listed repository into inn/own-code/<id> with Git, so repository jobs (agent/flow.rs
//! work_on_repo) have a separate copy to work in. Never touches a copy that is already there, and never the original.
//!
//! Differences from Bob: Bob fetched his own Git when the computer had none (self-work-tools.js ensureTool, which runs
//! in Node); Lightsmith uses the Git on the computer and says how to get it. Bob's own app as a repository ("Bob") is
//! not offered: Lightsmith's own code is added by its link like any other repository.

use crate::agent::repo_work::{self as rw, Repo};
use crate::{js, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What one Git run gave: its exit code (None when it didn't finish) and the last of what it said.
pub struct GitRan {
    pub code: Option<i32>,
    pub out: String,
}

/// self-work.js gitHelp: where to get Git on this system.
pub fn git_help(platform: &str) -> &'static str {
    match platform {
        "win32" => "Git isn't on this computer yet. Get it from git-scm.com (the usual installer is fine), then press Make the code copy again.",
        "darwin" => "Git isn't on this Mac yet. Open Terminal, type xcode-select --install, then press Make the code copy again.",
        _ => "Git isn't on this computer yet. Install it with your system's software manager (it's called git), then press Make the code copy again.",
    }
}

/// runGit: Git with these arguments in `cwd`, its output kept, stopped after ten minutes. Err when it can't start.
pub fn run_git(git: &Path, args: &[&str], cwd: &Path) -> Result<GitRan, String> {
    let mut c = std::process::Command::new(git);
    c.args(args).current_dir(cwd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    // Never wait on a sign-in prompt in a window nobody sees.
    c.env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let read = |r: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        })
    };
    let o = read(child.stdout.take().map(|x| Box::new(x) as Box<dyn std::io::Read + Send>));
    let e = read(child.stderr.take().map(|x| Box::new(x) as Box<dyn std::io::Read + Send>));
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if start.elapsed() > Duration::from_secs(600) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break None,
        }
    };
    let out = format!("{}{}", o.join().unwrap_or_default(), e.join().unwrap_or_default());
    Ok(GitRan { code, out: js::slice_from(&out, js::len16(&out).saturating_sub(2000)) })
}

/// self-work.js makeCodeCopy. `run` is Git (run_git, or a stand-in in tests).
pub fn make_code_copy(inn: &str, repo: &Repo, git: &Path, run: &dyn Fn(&Path, &[&str], &Path) -> Result<GitRan, String>, now_iso: &str) -> Map<String, Value> {
    let dir = PathBuf::from(rw::code_copy_dir(inn, repo));
    let ds = js::ps(&dir);
    let mut out = Map::new();
    out.insert("dir".into(), json!(ds));
    let fail = |mut out: Map<String, Value>, why: String| {
        out.insert("ok".into(), json!(false));
        out.insert("why".into(), json!(why));
        out
    };
    if dir.join(".git").exists() {
        out.insert("ok".into(), json!(true));
        out.insert("already".into(), json!(true));
        return out;
    }
    if dir.exists() {
        return fail(out, format!("There's already a folder at {ds} that isn't a code copy. Move it or delete it, then press Make the code copy again."));
    }
    let source = repo.source.trim().to_string();
    let https = source.len() >= 6 && source[..6].eq_ignore_ascii_case("https:");
    if source.is_empty() {
        return fail(out, "That repository needs an https link or a full folder path.".into());
    }
    if !https && !Path::new(&source).exists() {
        return fail(out, format!("The folder {source} isn't there."));
    }
    let root = Path::new(inn).join("own-code");
    let _ = std::fs::create_dir_all(&root);
    let _ = std::fs::create_dir_all(rw::patch_dir(inn, repo));
    let r = match run(git, &["clone", "--quiet", &source, &ds], &root) {
        Ok(r) => r,
        Err(e) => return fail(out, format!("Git couldn't start: {e}")),
    };
    if r.code != Some(0) {
        let said = js::trim(&r.out).to_string();
        let said = if said.is_empty() { format!("exit code {}", r.code.map(|c| c.to_string()).unwrap_or_else(|| "none (stopped after ten minutes)".into())) } else { js::slice_from(&said, js::len16(&said).saturating_sub(300)) };
        let hint = if https { " (is the internet on? A private repository needs Git on this computer to know your sign-in already; a folder you cloned yourself works too)" } else { "" };
        return fail(out, format!("Git couldn't copy {}{hint}. It said: {said}", repo.name));
    }
    // Commits need a name; this copy's own, so the computer's Git settings are never changed.
    for (k, v) in [("user.name", "Lightsmith"), ("user.email", "lightsmith@code-copy.invalid")] {
        let _ = run(git, &["-C", &ds, "config", k, v], &dir);
    }
    // The branch it started on, so jobs branch from (and patches compare with) the right one.
    if let Ok(h) = run(git, &["-C", &ds, "rev-parse", "--abbrev-ref", "HEAD"], &dir) {
        let b = h.out.trim().to_string();
        if h.code == Some(0) && b != "HEAD" && !b.is_empty() && b.len() <= 100 && b.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c)) {
            let _ = std::fs::write(root.join(format!("{}.json", repo.id)), serde_json::to_string_pretty(&json!({ "base": b, "source": source, "at": now_iso })).unwrap_or_default());
        }
    }
    out.insert("ok".into(), json!(true));
    out
}

/// POST /api/self-work/copy { repo }: make the code copy of one repository. Only on this computer, only with "Work on
/// repositories" on. Answers { ok, dir, why?, already?, gotGit, selfWork }.
pub fn post(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only on this computer itself.");
    }
    let cfg = b.cfg();
    if cfg.pointer("/selfWork/enabled") != Some(&Value::Bool(true)) {
        return Reply::err(409, "Turn on \"Work on repositories\" first.");
    }
    let want = c.body.as_ref().and_then(|x| x.get("repo")).map(|v| js::string(Some(v))).filter(|s| !s.is_empty()).unwrap_or_else(|| "bob".into());
    let Some(repo) = rw::repo_named(&cfg, &want) else {
        return Reply::err(404, "That repository isn't in the list.");
    };
    let view = |cfg: &Value| crate::settings::self_work_view(cfg);
    let answer = |mut o: Map<String, Value>, cfg: &Value| {
        o.insert("gotGit".into(), json!(false));
        o.insert("selfWork".into(), view(cfg));
        Reply::ok(Value::Object(o))
    };
    if repo.own {
        let mut o = Map::new();
        o.insert("ok".into(), json!(false));
        o.insert("why".into(), json!("Lightsmith's own code isn't offered here. Add its repository by its link, like any other."));
        return answer(o, &cfg);
    }
    let inn = js::string_or_empty(cfg.get("innDir"));
    if inn.is_empty() {
        return Reply::err(409, "There's no home folder set yet.");
    }
    let m = &b.machine;
    let Some(git) = m.on_path(if m.platform == "win32" { "git.exe" } else { "git" }) else {
        let mut o = Map::new();
        o.insert("ok".into(), json!(false));
        o.insert("why".into(), json!(git_help(&m.platform)));
        return answer(o, &cfg);
    };
    let r = make_code_copy(&inn, &repo, &git, &|g, a, cwd| run_git(g, a, cwd), &js::iso_time(js::now_ms()));
    let ok = r["ok"] == true;
    let line = if ok {
        format!("repositories: code copy of {} {} at {}", repo.name, if r["already"] == true { "already there" } else { "made" }, js::string_or_empty(r.get("dir")))
    } else {
        format!("repositories: code copy of {} not made: {}", repo.name, js::string_or_empty(r.get("why")))
    };
    crate::logbook::log(&cfg, "settings", &line);
    // The settings are read again, so the new copy shows as a project (config.rs apply_code_copy).
    answer(r, &b.cfg())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn repo(source: &str) -> Repo {
        Repo { id: "tool".into(), name: "Tool".into(), source: source.into(), own: false }
    }

    #[test]
    fn a_copy_is_cloned_named_and_its_branch_kept() {
        let inn = std::env::temp_dir().join(format!("ls-code-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&inn);
        std::fs::create_dir_all(&inn).unwrap();
        let calls = RefCell::new(Vec::<String>::new());
        let run = |_: &Path, a: &[&str], _: &Path| -> Result<GitRan, String> {
            calls.borrow_mut().push(a.join(" "));
            if a[0] == "clone" {
                std::fs::create_dir_all(Path::new(a[3]).join(".git")).unwrap();
            }
            Ok(GitRan { code: Some(0), out: if a.contains(&"rev-parse") { "main\n".into() } else { String::new() } })
        };
        let inn_s = js::ps(&inn);
        let r = make_code_copy(&inn_s, &repo("https://github.com/x/tool"), Path::new("git"), &run, "2026-12-21T09:00:00.000Z");
        assert_eq!(r["ok"], true, "{r:?}");
        let dir = js::ps(&inn.join("own-code").join("tool"));
        assert_eq!(calls.borrow()[0], format!("clone --quiet https://github.com/x/tool {dir}"));
        assert_eq!(calls.borrow()[1], format!("-C {dir} config user.name Lightsmith"));
        let base: Value = serde_json::from_str(&std::fs::read_to_string(inn.join("own-code").join("tool.json")).unwrap()).unwrap();
        assert_eq!(base, json!({ "base": "main", "source": "https://github.com/x/tool", "at": "2026-12-21T09:00:00.000Z" }));
        assert!(inn.join("own-code").join("patches").join("tool").is_dir());
        // Again: the copy is there, nothing is run.
        let n = calls.borrow().len();
        let again = make_code_copy(&inn_s, &repo("https://github.com/x/tool"), Path::new("git"), &run, "");
        assert_eq!((again["ok"].clone(), again["already"].clone(), calls.borrow().len()), (json!(true), json!(true), n));
        let _ = std::fs::remove_dir_all(&inn);
    }

    #[test]
    fn failures_say_why() {
        let inn = std::env::temp_dir().join(format!("ls-code-copy-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&inn);
        std::fs::create_dir_all(&inn).unwrap();
        let inn_s = js::ps(&inn);
        let refuse = |_: &Path, _: &[&str], _: &Path| -> Result<GitRan, String> { Ok(GitRan { code: Some(128), out: "fatal: repository not found\n".into() }) };
        let r = make_code_copy(&inn_s, &repo("https://github.com/x/tool"), Path::new("git"), &refuse, "");
        assert_eq!(r["why"], "Git couldn't copy Tool (is the internet on? A private repository needs Git on this computer to know your sign-in already; a folder you cloned yourself works too). It said: fatal: repository not found");
        let missing = js::ps(&inn.join("nowhere"));
        let r = make_code_copy(&inn_s, &repo(&missing), Path::new("git"), &refuse, "");
        assert_eq!(r["why"], json!(format!("The folder {missing} isn't there.")));
        std::fs::create_dir_all(inn.join("own-code").join("tool")).unwrap();
        let r = make_code_copy(&inn_s, &repo("https://github.com/x/tool"), Path::new("git"), &refuse, "");
        assert!(r["why"].as_str().unwrap().starts_with("There's already a folder at "));
        assert_eq!(git_help("darwin"), "Git isn't on this Mac yet. Open Terminal, type xcode-select --install, then press Make the code copy again.");
        let _ = std::fs::remove_dir_all(&inn);
    }
}
