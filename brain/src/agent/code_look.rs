//! Looking at a project without changing it: `code_map` (Bob's code-map.js) and `git_look` (git-look.js).
//!
//! code_map: one short line per source file (the file, its length, what its first comment says it is for, the main
//! names in it), so a small model sees the shape of a big codebase and opens only the file it needs. Built fresh on
//! each call. git_look: which files changed, what changed line by line, or the recent commits. Read-only, so no card;
//! a repository's own settings could start programs (fsmonitor, outside diff tools, text converters), so those are
//! switched off for every look.

use super::{Built, Env};
use crate::js;
use crate::outside::Outside;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const MAP_SKIP: &[&str] = &[".git", "node_modules", "Binaries", "Intermediate", "Saved", "DerivedDataCache", "build", ".gradle", ".idea", ".vs", "Build", "dist", "out", "vendor", "__pycache__", ".venv", "venv", "target", "coverage"];
const CODE_EXT: &[&str] = &["c", "h", "hpp", "cpp", "cc", "cs", "rs", "kt", "kts", "java", "py", "js", "mjs", "cjs", "ts", "tsx", "jsx", "go", "swift", "lua", "gd", "sh", "ps1", "patch", "diff"];
const MAX_FILES: usize = 2000;
/// About 4,000 tokens: fits a small model's context with room to work.
pub const MAP_CHARS: usize = 14_000;

fn rx(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).expect("a fixed pattern"))
}

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// What the file says it is for: its first comment line.
pub fn purpose_of(text: &str) -> String {
    static LINE: OnceLock<Regex> = OnceLock::new();
    static SKIP: OnceLock<Regex> = OnceLock::new();
    static VER: OnceLock<Regex> = OnceLock::new();
    static VER_IN: OnceLock<Regex> = OnceLock::new();
    static WORD: OnceLock<Regex> = OnceLock::new();
    let line = rx(&LINE, r#"^\s*(//+|#|/\*+|\*|"""|''')\s*(.+?)\s*(?:\*/|"""|''')?\s*$"#);
    let skip = rx(&SKIP, r"(?i)^(?:eslint|@ts-|-\*-|copyright|license|spdx|use strict)");
    let word = rx(&WORD, r"(?i)[a-z]{3}");
    for l in text.replace("\r\n", "\n").split('\n').take(30) {
        let Some(m) = line.captures(l) else { continue };
        // `#` starts a comment in Python and shell, not a C directive or a shebang line.
        if &m[1] == "#" {
            let after = l.trim_start().strip_prefix('#').unwrap_or("");
            if after.starts_with('!') || ["include", "pragma", "define", "if", "endif"].iter().any(|d| after.starts_with(d)) {
                continue;
            }
        }
        if word.is_match(&m[2]) && !skip.is_match(&m[2]) {
            let s = js::squash_space(&m[2]);
            let s = rx(&VER, r"^(?:[0-9]+\.[0-9]+\.[0-9]+[A-Za-z0-9_]*:?\s+)+").replace(&s, "").into_owned();
            return rx(&VER_IN, r"\s*\([0-9]+\.[0-9]+\.[0-9]+[A-Za-z0-9_]*\)").replace_all(&s, "").into_owned();
        }
    }
    String::new()
}

/// The main names a file defines: exported or top-level functions and classes.
pub fn names_in(text: &str) -> Vec<String> {
    static ALL: OnceLock<Vec<Regex>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        [
            // JavaScript and TypeScript.
            r"(?m)^export\s+(?:default\s+)?(?:async\s+)?(?:function\*?|class|const|let)\s+([A-Za-z_$][A-Za-z0-9_$]*)",
            r"(?m)^(?:async\s+)?function\s+([A-Za-z_$][A-Za-z0-9_$]*)",
            // Python, and top-level classes.
            r"(?m)^(?:class|def)\s+(?:[A-Z_]+_API\s+)?([A-Za-z_][A-Za-z0-9_]*)",
            // C#, C++, Java, Kotlin.
            r"(?m)^\s*(?:public\s+|internal\s+|private\s+)?(?:abstract\s+|sealed\s+|static\s+|partial\s+)*(?:class|struct|interface|enum)\s+(?:[A-Z_]+_API\s+)?([A-Za-z_][A-Za-z0-9_]*)",
            // Rust, Kotlin, Go.
            r"(?m)^\s*pub\s+(?:fn|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)",
            r"(?m)^\s*fun\s+([A-Za-z_][A-Za-z0-9_]*)",
            r"(?m)^func\s+(?:\([^)]*\)\s*)?([A-Za-z_][A-Za-z0-9_]*)",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("a fixed pattern"))
        .collect()
    });
    let t = text.replace("\r\n", "\n");
    let mut out: Vec<String> = Vec::new();
    for r in all {
        for m in r.captures_iter(&t) {
            if !out.iter().any(|x| x == &m[1]) {
                out.push(m[1].to_string());
            }
        }
    }
    out
}

/// What a patch file changes: the files it touches, lines added and taken out, what it is for, and the names it adds.
#[derive(Debug, Default, PartialEq)]
pub struct Patch {
    pub files: Vec<String>,
    pub plus: usize,
    pub minus: usize,
    pub what: String,
    pub names: Vec<String>,
}

pub fn patch_info(text: &str) -> Patch {
    static GIT: OnceLock<Regex> = OnceLock::new();
    static NEW: OnceLock<Regex> = OnceLock::new();
    static SUBJECT: OnceLock<Regex> = OnceLock::new();
    static API: OnceLock<Regex> = OnceLock::new();
    static FUNC: OnceLock<Regex> = OnceLock::new();
    static ROUTE: OnceLock<Regex> = OnceLock::new();
    let mut p = Patch::default();
    let mut subject = String::new();
    let mut added: Vec<&str> = Vec::new();
    let t = text.replace("\r\n", "\n");
    for l in t.split('\n') {
        let named = rx(&GIT, r"^diff --git a/\S+ b/(\S+)").captures(l).or_else(|| rx(&NEW, r"^\+\+\+ b/(\S+)").captures(l));
        if let Some(m) = named {
            if !p.files.iter().any(|f| f == &m[1]) {
                p.files.push(m[1].to_string());
            }
            continue;
        }
        if subject.is_empty() {
            if let Some(m) = rx(&SUBJECT, r"^Subject:\s*(?:\[PATCH[^\]]*\]\s*)?(.+)").captures(l) {
                subject = m[1].trim().to_string();
            }
        }
        if l.starts_with("---") || l.starts_with("+++") {
            continue;
        }
        if let Some(a) = l.strip_prefix('+') {
            p.plus += 1;
            added.push(a);
        } else if l.starts_with('-') {
            p.minus += 1;
        }
    }
    let body = added.join("\n");
    p.what = if subject.is_empty() { purpose_of(&body) } else { subject };
    let mut add = |n: &str| {
        if !n.is_empty() && !p.names.iter().any(|x| x == n) && !["if", "for", "while", "switch", "return", "sizeof", "defined"].contains(&n) {
            p.names.push(n.to_string());
        }
    };
    for m in rx(&API, r"\b(?:LLAMA_API|GGML_API|GGML_BACKEND_API)\s+[A-Za-z0-9_\s*]+?\b([A-Za-z_][A-Za-z0-9_]*)\s*\(").captures_iter(&body) {
        add(&m[1]);
    }
    for m in rx(&FUNC, r"(?m)^(?:static\s+|inline\s+)*[A-Za-z_][A-Za-z0-9_:<>]*[\s*&]+([A-Za-z_][A-Za-z0-9_:]*)\s*\([^;]*$").captures_iter(&body) {
        add(m[1].rsplit("::").next().unwrap_or(""));
    }
    for m in rx(&ROUTE, r#""(/[a-z][A-Za-z0-9_\-/]*)""#).captures_iter(&body) {
        add(&m[1]);
    }
    for n in names_in(&body) {
        add(&n);
    }
    p
}

struct Item {
    rel: String,
    lines: usize,
    what: String,
    names: Vec<String>,
    /// The files a patch changes: the first four, and the first only.
    touch: String,
    touch1: String,
}

fn cut(s: &str, n: usize) -> String {
    if js::len16(s) > n {
        format!("{}…", js::slice(s, n - 1))
    } else {
        s.to_string()
    }
}

/// The map of `root`. `skip` leaves out files that may not be read.
pub fn code_map(root: &Path, skip: &dyn Fn(&Path) -> bool, max_chars: usize) -> String {
    fn walk(dir: &Path, skip: &dyn Fn(&Path) -> bool, files: &mut Vec<PathBuf>) {
        let mut all: Vec<(String, bool)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir())))
            .collect();
        // localeCompare where the names' order is certain, else close enough. One rule for the whole folder.
        let key = super::run_tools::locale_key;
        if all.iter().all(|a| key(&a.0).is_some()) {
            all.sort_by_cached_key(|a| key(&a.0));
        } else {
            all.sort_by(|a, b| crate::settings::locale_cmp(&a.0, &b.0));
        }
        for (name, is_dir) in all {
            if files.len() >= MAX_FILES {
                return;
            }
            let full = dir.join(&name);
            if is_dir {
                if !MAP_SKIP.contains(&name.as_str()) && !name.starts_with('.') {
                    walk(&full, skip, files);
                }
            } else if CODE_EXT.contains(&ext(&name).as_str()) && !skip(&full) {
                files.push(full);
            }
        }
    }
    let mut files = Vec::new();
    walk(root, skip, &mut files);
    let mut items: Vec<Item> = Vec::new();
    let mut total = 0;
    for f in files {
        if std::fs::metadata(&f).map_or(true, |m| m.len() > 2_000_000) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&f) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let lines = text.split('\n').count();
        total += lines;
        let rel = f.strip_prefix(root).unwrap_or(&f).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        if ["patch", "diff"].contains(&ext(&rel).as_str()) {
            let p = patch_info(&text);
            let n = p.files.len();
            let (mut touch, mut touch1) = (String::new(), String::new());
            if n > 0 {
                let more = if n > 4 { format!(", +{} more", n - 4) } else { String::new() };
                touch = format!(" {{changes {}{more}; +{}/-{}}}", p.files[..n.min(4)].join(", "), p.plus, p.minus);
                touch1 = format!(" {{changes {}{}}}", p.files[0], if n > 1 { format!(" +{}", n - 1) } else { String::new() });
            }
            items.push(Item { rel, lines, what: p.what, names: p.names, touch, touch1 });
        } else {
            items.push(Item { rel, lines, what: purpose_of(&text), names: names_in(&text), touch: String::new(), touch1: String::new() });
        }
    }
    let shown = js::ps(root);
    if items.is_empty() {
        return format!("No source files in {shown}.");
    }
    let head = format!("{} source files, {total} lines, in {shown}. Open only the file you need with read_file (with line for an error's file:line).\n", items.len());
    // Shorter and shorter until it fits: full lines, then shorter notes, then names only, then one line per folder. A
    // patch keeps the files it changes for as long as anything but the names of the files is shown.
    #[derive(PartialEq)]
    enum Touch {
        WithRest,
        Always,
        First,
    }
    let tiers = [(110, 8, Touch::WithRest), (60, 3, Touch::WithRest), (40, 2, Touch::WithRest), (55, 0, Touch::WithRest), (0, 4, Touch::WithRest), (0, 0, Touch::Always), (0, 0, Touch::First), (0, 0, Touch::WithRest)];
    for (w, k, t) in tiers {
        let body: Vec<String> = items
            .iter()
            .map(|x| {
                let what = if w > 0 && !x.what.is_empty() { format!(": {}", cut(&x.what, w)) } else { String::new() };
                let touch = match t {
                    Touch::First => x.touch1.as_str(),
                    Touch::WithRest if w == 0 && k == 0 => "",
                    _ => x.touch.as_str(),
                };
                let names = if k > 0 && !x.names.is_empty() { format!(" [{}{}]", x.names[..k.min(x.names.len())].join(", "), if x.names.len() > k { ", …" } else { "" }) } else { String::new() };
                format!("{} ({}){what}{touch}{names}", x.rel, x.lines)
            })
            .collect();
        let body = body.join("\n");
        if js::len16(&head) + js::len16(&body) <= max_chars {
            return head + &body;
        }
    }
    let mut dirs: Vec<(String, usize)> = Vec::new();
    for x in &items {
        let d = x.rel.split_once('/').map_or(".", |(d, _)| d).to_string();
        match dirs.iter_mut().find(|e| e.0 == d) {
            Some(e) => e.1 += 1,
            None => dirs.push((d, 1)),
        }
    }
    let folded = dirs.iter().map(|(d, n)| format!("{d}/ ({n} files)")).collect::<Vec<_>>().join("\n");
    format!("{head}{}\n(Too many files for one map: call code_map again with one of these folders.)", cut(&folded, max_chars))
}

// ---------------------------------------------------------------- git_look

const GIT_LOOKS: &[&str] = &["status", "changes", "history"];
const MAX_GIT_OUT: usize = 12_000;
const GIT_LIMIT: Duration = Duration::from_secs(15);
/// Settings that would let a repository run something of its own, off for every call.
const SAFE: &[&str] = &["-c", "core.fsmonitor=false", "-c", "core.hooksPath=", "-c", "core.pager=cat", "-c", "diff.external=", "-c", "core.sshCommand=", "--no-pager"];

pub fn git_args(what: &str, file: &str) -> Result<Vec<String>, String> {
    let look: &[&str] = match what {
        "status" => &["status", "--short", "--branch"],
        "changes" => &["diff", "--no-ext-diff", "--no-textconv", "--no-color", "HEAD"],
        "history" => &["log", "--no-color", "--date=short", "--pretty=format:%h %ad %an: %s", "-n", "20"],
        _ => return Err(format!("what must be one of: {}", GIT_LOOKS.join(", "))),
    };
    let mut a: Vec<String> = SAFE.iter().chain(look).map(|s| s.to_string()).collect();
    if !file.is_empty() && what != "status" {
        a.extend(["--".to_string(), file.to_string()]);
    }
    Ok(a)
}

/// git's answer in the tool's words. `ran` is Err when git couldn't be started.
pub fn git_answer(what: &str, ran: Result<crate::runner::Ran, String>) -> String {
    let r = match ran {
        Ok(r) => r,
        Err(e) if e.contains("ENOENT") => return "Error: git isn't installed on this computer, so the changes can't be looked at this way. Read the files instead.".into(),
        Err(e) => return format!("Error: git said: {}", js::slice(e.trim(), 300)),
    };
    let (out, err) = (String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    if r.code != Some(0) {
        if err.to_lowercase().contains("not a git repository") {
            return "Error: that folder isn't a git repository.".into();
        }
        let why = if err.trim().is_empty() && r.code.is_none() { "it took too long and was stopped" } else { err.trim() };
        return format!("Error: git said: {}", js::slice(why, 300));
    }
    let t = js::trim(&out);
    if t.is_empty() {
        return match what {
            "status" => "Nothing changed since the last commit.",
            "changes" => "No changes since the last commit.",
            _ => "No commits yet.",
        }
        .into();
    }
    let n = js::len16(t);
    if n > MAX_GIT_OUT {
        format!("{}\n({} more characters. Ask for one file to see the rest.)", js::slice(t, MAX_GIT_OUT), n - MAX_GIT_OUT)
    } else {
        t.to_string()
    }
}

// ---------------------------------------------------------------- the tools

fn projects(env: &Env) -> Vec<(String, PathBuf)> {
    env.cfg.get("projects").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, v)| v.as_str().filter(|s| !s.is_empty()).map(|s| (k.clone(), PathBuf::from(s)))).collect()
}

/// The folder a call names: a full path, a project by name, or the main project. None when there is none.
fn root_of(env: &Env, args: &Value) -> Result<Option<PathBuf>, String> {
    let all = projects(env);
    let given = |k: &str| js::string_or_empty(args.get(k));
    let (project, folder) = (given("project"), given("folder"));
    let named = |n: &str| all.iter().find(|p| p.0 == n).map(|p| p.1.clone());
    if !project.is_empty() && named(&project).is_none() {
        let known: Vec<&str> = all.iter().map(|p| p.0.as_str()).collect();
        return Err(format!("Unknown project. I know: {}", if known.is_empty() { "none yet".to_string() } else { known.join(", ") }));
    }
    if !folder.is_empty() {
        return super::run_tools::resolve_user_path(env, &folder).map(Some);
    }
    Ok(named(&project).or_else(|| named(&js::string_or_empty(env.cfg.get("defaultProject")))).or_else(|| all.first().map(|p| p.1.clone())))
}

fn read_roots(env: &Env) -> Vec<PathBuf> {
    env.cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect()
}

pub fn map_tool(env: &Env, args: &Value) -> Built<Result<String, String>> {
    use super::run_tools::{is_inside, is_sensitive};
    let root = match root_of(env, args) {
        Ok(Some(r)) => r,
        Ok(None) => return Ok(Err("No projects are set up yet. Give me a full folder path to map.".into())),
        Err(e) => return Ok(Err(e)),
    };
    if !read_roots(env).iter().any(|r| is_inside(r, &root)) && !projects(env).iter().any(|(_, r)| is_inside(r, &root)) {
        return Ok(Err(format!("I'm not allowed to read {}.", js::ps(&root))));
    }
    if !root.is_dir() {
        return Ok(Err(format!("There's no folder at {}.", js::ps(&root))));
    }
    // A file whose privacy can't be worked out stays off the map.
    Ok(Ok(code_map(&root, &|f| is_sensitive(env, f).unwrap_or(true), MAP_CHARS)))
}

pub fn git_tool(env: &Env, outside: &dyn Outside, args: &Value) -> Built<Result<String, String>> {
    use super::run_tools::{is_inside, is_sensitive};
    let root = match root_of(env, args) {
        Ok(Some(r)) => r,
        Ok(None) => return Ok(Err("No project is set up yet. Name a folder.".into())),
        Err(e) => return Ok(Err(e)),
    };
    if !read_roots(env).iter().any(|r| is_inside(r, &root)) {
        return Ok(Err(format!("I'm not allowed to look in {}.", js::ps(&root))));
    }
    let file = js::string_or_empty(args.get("file"));
    if is_sensitive(env, &root)? || (!file.is_empty() && is_sensitive(env, &js::resolve(&root.join(&file)))?) {
        return Ok(Err(super::run_tools::SECRET_MSG.into()));
    }
    let what = js::string_or_empty(args.get("what"));
    let look = match git_args(&what, &file) {
        Ok(a) => a,
        Err(e) => return Ok(Err(e)),
    };
    let mut a = vec!["-C".to_string(), js::ps(&root)];
    a.extend(look);
    let mut vars: BTreeMap<String, String> = env.machine.as_ref().map(|m| m.env.clone()).unwrap_or_default();
    vars.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
    vars.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
    let ran = outside.start("git", &a, &vars, b"", GIT_LIMIT);
    Ok(Ok(git_answer(&what, ran)))
}

/// `git changes: <where> (<file>)` and `map the code in <where>`.
pub fn summary(name: &str, args: &Value) -> String {
    let given = |k: &str| js::string_or_empty(args.get(k));
    let place = [given("folder"), given("project")].into_iter().find(|s| !s.is_empty());
    if name == "code_map" {
        return format!("map the code in {}", place.unwrap_or_else(|| "the main project".into()));
    }
    let file = given("file");
    format!("git {}: {}{}", js::string(args.get("what")), place.unwrap_or_else(|| "main project".into()), if file.is_empty() { String::new() } else { format!(" ({file})") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Ran;

    #[test]
    fn a_files_purpose_and_names() {
        assert_eq!(purpose_of("#!/bin/sh\n# 1.2.3: Starts  the app (1.2.4)\n"), "Starts the app");
        assert_eq!(purpose_of("#include <x.h>\n// Copyright me\n/* Draws a map */\n"), "Draws a map");
        assert_eq!(purpose_of("let a = 1;\n"), "");
        assert_eq!(names_in("export async function go() {}\nclass Cat {}\npub fn dog() {}\nfunc (s *S) Run() {}\n"), ["go", "Cat", "dog", "Run"]);
    }

    #[test]
    fn a_patch_says_what_it_changes() {
        let p = patch_info("Subject: [PATCH 1/2] Faster cache\ndiff --git a/src/a.cpp b/src/a.cpp\n--- a/src/a.cpp\n+++ b/src/a.cpp\n@@\n-old\n+LLAMA_API int llama_go(void);\n+static bool warm(int n) {\n+  svr.Get(\"/slots\", h);\n");
        assert_eq!((p.files, p.plus, p.minus, p.what.as_str()), (vec!["src/a.cpp".to_string()], 3, 1, "Faster cache"));
        assert_eq!(p.names, ["llama_go", "warm", "/slots"]);
    }

    #[test]
    fn a_big_project_is_folded_until_it_fits() {
        let d = std::env::temp_dir().join(format!("ls-map-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(d.join("node_modules")).unwrap();
        std::fs::write(d.join("node_modules/x.js"), "// no\n").unwrap();
        std::fs::write(d.join("key.js"), "// secret\n").unwrap();
        for i in 0..40 {
            std::fs::write(d.join(format!("src/file{i:02}.js")), format!("// Part number {i} of the thing\nexport function part{i}() {{}}\n")).unwrap();
        }
        let skip = |f: &Path| f.ends_with("key.js");
        let all = code_map(&d, &skip, MAP_CHARS);
        assert!(all.starts_with("40 source files, 120 lines, in "), "{all}");
        assert!(all.contains("src/file07.js (3): Part number 7 of the thing [part7]") && !all.contains("secret") && !all.contains("node_modules"));
        let small = code_map(&d, &skip, 500);
        assert!(small.contains("src/ (40 files)") && small.contains("call code_map again"), "{small}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gits_answers() {
        let ran = |code, out: &str, err: &str| Ok(Ran { code, stdout: out.into(), stderr: err.into() });
        assert_eq!(git_answer("status", ran(Some(0), "\n", "")), "Nothing changed since the last commit.");
        assert_eq!(git_answer("status", ran(Some(128), "", "fatal: not a git repository")), "Error: that folder isn't a git repository.");
        assert!(git_answer("status", Err("spawn git ENOENT".into())).starts_with("Error: git isn't installed"));
        assert!(git_answer("changes", ran(None, "", "")).contains("took too long"));
        assert!(git_answer("changes", ran(Some(0), &"x".repeat(12_005), "")).ends_with("(5 more characters. Ask for one file to see the rest.)"));
        assert!(git_args("push", "").is_err());
        let a = git_args("changes", "a.rs").unwrap();
        assert_eq!(a[a.len() - 2..], ["--", "a.rs"]);
        assert!(a.contains(&"--no-ext-diff".to_string()));
    }
}
