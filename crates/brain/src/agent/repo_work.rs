//! Work on repositories: the managed job a work_on_repo call runs (Bob's self-work.js selfWorkParts and
//! self-work-plan.js). The coding hat plans the job as a numbered task list, then does one task at a time from a notes
//! file (inn/own-code/notes/<repo>/<job>.md) that holds the job, the tasks and what was learned; the notes are
//! shortened by the same brain when they grow long. The runner is flow.rs `work_on_repo`; this file is the words and
//! the bookkeeping, with no brain and no computer in it.
//!
//! Differences from Bob (flow.rs repo_job): Bob's own app as the repository isn't offered (Lightsmith's own code is
//! added by its link); "Other Bobs help" (Bob-Net helpers) isn't ported, so the job runs on this computer alone and
//! says so; and Lightsmith doesn't fetch Git or Node.js when they're missing: with no Git the job says how to get it,
//! with no Node.js a JavaScript repository's checks don't run and the report says so ([`NO_NODE`]).

use serde_json::Value;

/// Added to the brief when the repository has a package.json and the computer has no Node.js.
pub const NO_NODE: &str = "Node.js isn't installed on this computer, so this repository's JavaScript checks (its npm scripts) can't run here. Run the checks that can, and say plainly in your report which ones didn't run.";

/// Characters (~6K tokens): past this the notes are shortened.
pub const NOTES_MAX: usize = 24000;
pub const NOTES_TARGET: usize = 9000;
// Not ported on purpose (the do-not-port rules, 21 Dec 2026): Bob's caps of 12 tasks a plan (more were dropped
// silently) and 40 steps a task (10 for the setup, 20 for the wrap-up). A plan has as many tasks as the job needs,
// and each runs until it is done.
/// Long memory sizes for this job: 512K, or 1M when picked (self-work.js SELF_CTX).
const SELF_CTX: [u64; 2] = [524288, 1048576];

/// self-work.js selfCtx.
pub fn self_ctx(cfg: &Value) -> u64 {
    cfg.pointer("/selfWork/ctx").and_then(Value::as_u64).filter(|c| SELF_CTX.contains(c)).unwrap_or(SELF_CTX[0])
}

/// One repository the user listed (self-work.js cleanRepos), as work_on_repo needs it.
#[derive(Debug, Clone)]
pub struct Repo {
    pub id: String,
    pub name: String,
    pub source: String,
    /// Bob's own app (repository "Bob").
    pub own: bool,
}

/// self-work.js reposOf: Bob's own app first, then the listed ones.
pub fn repos_of(cfg: &Value) -> Vec<Repo> {
    let mut out = vec![Repo { id: "bob".into(), name: "Bob".into(), source: String::new(), own: true }];
    out.extend(crate::config::clean_repos(cfg.pointer("/selfWork/repos")).iter().map(|r| Repo {
        id: r["id"].as_str().unwrap_or("").into(),
        name: r["name"].as_str().unwrap_or("").into(),
        source: r["source"].as_str().unwrap_or("").into(),
        own: false,
    }));
    out
}

/// self-work.js projectName.
pub fn project_name(repo: &Repo) -> String {
    format!("{} (code copy)", repo.name)
}

/// self-work.js repoNamed: by id, name or project name, then by slug. No name means Bob's own app.
pub fn repo_named(cfg: &Value, want: &str) -> Option<Repo> {
    let w = want.trim().to_lowercase();
    let all = repos_of(cfg);
    if w.is_empty() {
        return all.into_iter().next();
    }
    let slug = crate::config::repo_slug(&w);
    all.iter().find(|r| r.id == w || r.name.to_lowercase() == w || project_name(r).to_lowercase() == w).or_else(|| all.iter().find(|r| r.id == slug)).cloned()
}

/// codeCopyDir, under the inn.
pub fn code_copy_dir(inn: &str, repo: &Repo) -> String {
    join(&join(inn, "own-code"), &repo.id)
}

/// patchDir.
pub fn patch_dir(inn: &str, repo: &Repo) -> String {
    join(&join(&join(inn, "own-code"), "patches"), &repo.id)
}

/// notesFile.
pub fn notes_file(inn: &str, repo: &Repo, job_id: &str) -> String {
    join(&join(&join(&join(inn, "own-code"), "notes"), &repo.id), &format!("{job_id}.md"))
}

fn join(a: &str, b: &str) -> String {
    std::path::Path::new(a).join(b).to_string_lossy().into_owned()
}

/// self-work-plan.js jobId: the minute (UTC, from an ISO time) and the job's first words.
pub fn job_id(job: &str, iso_now: &str) -> String {
    let stamp: String = iso_now.chars().take(16).map(|c| if c == ':' || c == 'T' { '-' } else { c }).collect();
    let words: String = crate::config::repo_slug(job).chars().take(30).collect();
    format!("{stamp}-{}", if words.is_empty() { "job".to_string() } else { words })
}

/// self-work.js baseOf: the branch the copy started on (saved beside it when it was made), else main.
pub fn base_of(saved: Option<&str>) -> String {
    let b = saved.and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| v["base"].as_str().map(str::to_string)).unwrap_or_default();
    let ok = !b.is_empty() && b.len() <= 100 && b.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c));
    if ok { b } else { "main".into() }
}

/// What the coding hat is told (self-work.js selfWorkParts): the brief (where, the job, the house rules), the setup
/// (a clean branch) and the wrap-up (checks, commit, patch, report). `user` fills Bob's {{USER}} marker, which Node
/// leaves in these texts as they are.
pub struct Parts {
    pub brief: String,
    pub setup: String,
    pub wrap_up: String,
}

pub fn parts(job: &str, repo: &Repo, dir: &str, patches: &str, base: &str, today: &str, run_on: bool, user: &str) -> Parts {
    let slug = { let s = crate::config::repo_slug(job); if s.is_empty() { "change".to_string() } else { s } };
    let branch = format!("bob/{slug}-{today}");
    let where_ = format!("You're working on {user}'s repository \"{}\". Work only in its code copy at {dir}, a separate git copy of {}. The original is never changed: {user} reviews your change and takes it in.", repo.name, repo.source);
    let look = format!("Look first: read the house rules this repository has, if any (README, CONTRIBUTING, CLAUDE.md or AGENTS.md, in {dir} or its .github folder), and follow them. Start with code_map (project \"{}\") to see which files matter, then search_files and read_file only those (an error's file:line: read_file with line) until you understand every function you'll touch. Never guess what a file says.", project_name(repo));
    let rules = "Make small, focused edits with edit_file and write_file, in the style the code already has.";
    let check = format!("Check: find how this repository checks itself (its house rules, package.json scripts, a Makefile, a test folder) and run that with run_command (cwd {dir}); for an npm script use node --run <script>. Read the output, fix what fails and run it again. Never skip, delete or weaken a test to get it green. If it has no tests, say so; don't invent a pass.");
    let off = "The Run programs Hand is off, so you can't make a branch or run the tests. Edit the files, and say so in your report: switching on Run programs (Settings, Hands) lets you do both next time.";
    let brief = [where_.as_str(), "", &format!("## What {user} asked\n{}", job.trim()), "", "## House rules", &look, rules, if run_on { &check } else { off }].join("\n");
    let setup = if run_on {
        format!("{where_}\n\nGet the code copy ready, nothing else: run_command git status (cwd {dir}). If it shows changes from an earlier job, stop and say so instead of mixing them in. Otherwise: git switch {base}, git pull (to start from the newest code), then git switch -c {branch}. Say the branch name.")
    } else {
        String::new()
    };
    let wrap_up = if run_on {
        format!("{brief}\n\n## Wrapping up\n1. Run the check once more and read the result. If it fails, fix it if it's small; otherwise report it.\n2. When it passes: git add -A, then git commit -m \"<one line on what changed>\", then git format-patch {base} -o {patches}. Never push: {user} looks it over and sends it.\n3. Report honestly: the branch ({branch}), the files changed and why, what you ran and the real result (passed, failed or not run), and the patch file. Anything failing or unfinished goes first.")
    } else {
        format!("{brief}\n\n## Wrapping up\nReport honestly: the files changed and why, and that nothing was run. Anything unfinished goes first.")
    };
    Parts { brief, setup, wrap_up }
}

/// self-work-plan.js planTask.
pub fn plan_task(brief: &str) -> String {
    format!("{brief}\n\n## Right now: plan only\nRead and search only: don't edit, write or run anything yet. Look until you know which files matter. Then split the job into small tasks, each one a step that can be done and checked on its own, in the order to do them. Tag each one:\n- [research] reading or looking something up, no changes (another Bob may do these at the same time as you);\n- [edit] changing files;\n- [check] running the tests or a build and fixing what fails.\nDon't add the final commit and patch: that comes by itself at the end. One task is fine for a small job.\n\nEnd your answer with exactly this block:\nTASKS\n1. [research] <what to find out> | files: <paths or \"-\">\n2. [edit] <what to change> | files: <paths>\n3. [check] <what to run>\nEND TASKS")
}

/// One task of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub n: usize,
    pub kind: String,
    pub title: String,
    pub files: String,
    pub state: String,
}

/// self-work-plan.js parseTasks: "1. [edit] Add the switch | files: a.js, b.js", from the last line that is just
/// "TASKS" up to the "END TASKS" after it.
pub fn parse_tasks(text: &str) -> Vec<Task> {
    let head = super::jsre::all(r"^[ \t#*]*TASKS[ \t*:]*$", "gm", text);
    let Some((at, whole)) = head.last().and_then(|m| m[0].clone()) else { return Vec::new() };
    let start = at + whole.len();
    let body = match text[start..].find("END TASKS") {
        Some(e) => &text[start..start + e],
        None => &text[start..],
    };
    let mut out = Vec::new();
    for line in body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        let Some(m) = super::jsre::first(r"^\s*(\d{1,2})[.)]\s*\[(research|edit|check)\]\s*(.+?)\s*$", "i", line) else { continue };
        let kind = m[2].as_ref().map(|g| g.1.to_lowercase()).unwrap_or_default();
        let rest = m[3].as_ref().map(|g| g.1.clone()).unwrap_or_default();
        // JS split on the files marker: the title before the first, the files between the first and any second.
        let (title, files) = match super::jsre::first(r"\s*\|\s*files?:\s*", "i", &rest).and_then(|m| m[0].clone()) {
            Some((at, sep)) => {
                let after = &rest[at + sep.len()..];
                let files = match super::jsre::first(r"\s*\|\s*files?:\s*", "i", after).and_then(|m| m[0].clone()) {
                    Some((b, _)) => after[..b].to_string(),
                    None => after.to_string(),
                };
                (rest[..at].to_string(), files)
            }
            None => (rest.clone(), String::new()),
        };
        if title.trim().is_empty() {
            continue;
        }
        let files = if files.trim() == "-" { String::new() } else { crate::js::slice(files.trim(), 300) };
        out.push(Task { n: out.len() + 1, kind, title: crate::js::slice(title.trim(), 300), files, state: "to do".into() });
    }
    out
}

/// self-work-plan.js notesText.
pub fn notes_text(repo: &Repo, job: &str, tasks: &[Task], learned: &[String]) -> String {
    let first = crate::js::slice(job.trim().split('\n').next().unwrap_or(""), 120);
    let mut lines = vec![format!("# {}: {first}", repo.name), String::new(), "## The job".into(), job.trim().to_string(), String::new(), "## Tasks".into()];
    lines.extend(tasks.iter().map(|t| format!("{}. [{}] {}{}: {}", t.n, t.kind, t.title, if t.files.is_empty() { String::new() } else { format!(" (files: {})", t.files) }, t.state)));
    lines.extend([String::new(), "## What we know so far".into()]);
    if learned.is_empty() {
        lines.push("(nothing yet)".into());
    } else {
        lines.extend(learned.iter().cloned());
    }
    lines.join("\n")
}

/// self-work-plan.js needsCompress.
pub fn needs_compress(learned: &[String], max: usize) -> bool {
    crate::js::len16(&learned.join("\n")) > max
}

/// self-work-plan.js compressTask.
pub fn compress_task(learned: &[String]) -> String {
    let words = (NOTES_TARGET as f64 / 6.0).round() as usize;
    format!("These are your working notes from a coding job that's still going. They've grown too long. Rewrite them in under {words} words, as short bullets. Keep every file path, function name, decision, test result and open problem that the remaining tasks could need; drop repetition, raw tool output and anything already settled and no longer needed. Don't add anything that isn't in the notes. Use no tools. Answer with the bullets only.\n\n{}", learned.join("\n"))
}

/// self-work-plan.js learnedFrom: a finished task's report, cut to its last `max` characters.
pub fn learned_from(n: usize, kind: &str, title: &str, text: &str, max: usize) -> String {
    let t = if text.is_empty() { "(no report)".to_string() } else { text.to_string() };
    let t = super::jsre::replace(r"\s+\n", "g", &t, "\n");
    let t = t.trim();
    format!("- Task {n} ({kind}, {title}): {}", { let n = crate::js::len16(t); crate::js::slice_from(t, n.saturating_sub(max)) })
}

/// self-work-plan.js taskBrief.
pub fn task_brief(brief: &str, notes: &str, task: &Task, run_on: bool) -> String {
    let how = match task.kind.as_str() {
        "research" => "Read and search only; change nothing. End with what you found, in short bullets with file paths.",
        "check" if run_on => "Run the check with run_command, read the output, fix what fails and run it again. Never skip, delete or weaken a test.",
        "check" => "Run programs is off, so say exactly how to run the check instead.",
        _ => "Make this change only, in small edits (read before you edit). End with what you changed, file by file.",
    };
    let files = if task.files.is_empty() { String::new() } else { format!("\nFiles: {}", task.files) };
    format!("{brief}\n\n## Where the job stands (your notes)\n{notes}\n\n## Your task now: {}. [{}] {}{files}\n{how} Do this task only; the notes say what the others are.", task.n, task.kind, task.title)
}

/// self-work-plan.js compactMessages: once the whole conversation passes `max_chars`, old tool results (all but the
/// newest `keep`, then all but the newest two) are cut to their first 400 characters. The system message, the task
/// and the brain's own words are never cut. Returns how many were cut.
pub fn compact_messages(messages: &mut [Value], max_chars: usize) -> usize {
    const KEEP: usize = 6;
    const STUB: usize = 400;
    let size = |m: &[Value]| m.iter().map(|x| crate::js::len16(x["content"].as_str().unwrap_or(""))).sum::<usize>();
    if max_chars == 0 || size(messages) <= max_chars {
        return 0;
    }
    let tools: Vec<usize> = messages.iter().enumerate().filter(|(_, m)| m["role"] == "tool").map(|(i, _)| i).collect();
    let mut cut = 0;
    for k in [KEEP, KEEP.min(2)] {
        for &i in &tools[..tools.len().saturating_sub(k)] {
            let c = messages[i]["content"].as_str().unwrap_or("").to_string();
            let len = crate::js::len16(&c);
            if len <= STUB + 200 {
                continue;
            }
            messages[i]["content"] = Value::String(format!("{}\n[... {} more characters of this older result were set aside to save memory; read it again if you need it]", crate::js::slice(&c, STUB), len - STUB));
            cut += 1;
            if size(messages) <= max_chars {
                return cut;
            }
        }
    }
    cut
}

/// self-work-plan.js charsFor: characters a brain's memory holds, roughly (3 per token), with room for its answer.
pub fn chars_for(ctx_tokens: u64) -> usize {
    (ctx_tokens as f64 * 3.0 * 0.7).floor() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_come_from_the_last_block() {
        let t = parse_tasks("Plan.\n\nTASKS\n1. [research] Old | files: -\nEND TASKS\nAgain:\nTASKS\n1. [edit] Change add() | files: app.js, b.js\n2) [CHECK] Run tests\nnot a task\nEND TASKS\n3. [edit] after");
        assert_eq!(t.len(), 2);
        assert_eq!(t[0], Task { n: 1, kind: "edit".into(), title: "Change add()".into(), files: "app.js, b.js".into(), state: "to do".into() });
        assert_eq!((t[1].kind.as_str(), t[1].title.as_str(), t[1].files.as_str()), ("check", "Run tests", ""));
        assert!(parse_tasks("no block").is_empty());
    }

    #[test]
    fn notes_and_learned_lines() {
        let repo = Repo { id: "shed".into(), name: "Shed".into(), source: "https://x/shed".into(), own: false };
        let tasks = vec![Task { n: 1, kind: "edit".into(), title: "Fix add".into(), files: "app.js".into(), state: "done".into() }];
        assert_eq!(notes_text(&repo, "Fix it\nmore", &tasks, &[]), "# Shed: Fix it\n\n## The job\nFix it\nmore\n\n## Tasks\n1. [edit] Fix add (files: app.js): done\n\n## What we know so far\n(nothing yet)");
        assert_eq!(learned_from(2, "edit", "Fix", "abc  \ndef", 5), "- Task 2 (edit, Fix): c\ndef");
        assert_eq!(learned_from(0, "plan", "the plan", "", 3000), "- Task 0 (plan, the plan): (no report)");
    }

    #[test]
    fn job_ids_and_bases() {
        assert_eq!(job_id("Make add() add!", "2026-03-14T09:26:00.000Z"), "2026-03-14-09-26-make-add-add");
        assert_eq!(base_of(Some(r#"{"base":"develop"}"#)), "develop");
        assert_eq!(base_of(Some(r#"{"base":"bad branch"}"#)), "main");
        assert_eq!(base_of(None), "main");
    }

    #[test]
    fn old_tool_results_are_cut_first() {
        let big = "x".repeat(1000);
        let mut m: Vec<Value> = (0..8).map(|_| serde_json::json!({ "role": "tool", "content": big })).collect();
        assert_eq!(compact_messages(&mut m, 100_000), 0);
        let n = compact_messages(&mut m, 6500);
        assert_eq!(n, 4);
        assert!(m[0]["content"].as_str().unwrap().contains("600 more characters"));
        assert_eq!(m[7]["content"].as_str().unwrap().len(), 1000);
    }
}
