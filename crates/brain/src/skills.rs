// Skills: short Markdown files that say how to work on one kind of job (how to review, how to write a proof Lean
// checks, how to cite sources). Lightsmith's own, not part of Bob. They hold no facts (facts go through lookup,
// knowledge.rs) and need no training, so they work with every model and can be edited at any time.
//
// Off by default: everything here waits for `"skills": true` in settings.json (Settings, Tools, "Skills"), so a default
// home's requests stay byte for byte Bob's. With it on, a skill loads three ways:
// - by job, automatically: the job's own skill (front matter `job:`) goes with every request of that job. The chat's
//   rides in the turn note (agent/flow.rs), the reviewer's at the end of its job message, housekeeping's and a
//   routine step's at the end of their system prompt;
// - the model picks: skills with no job are listed one line each in the `use_skill` tool, last in the tool list; the
//   skill's text comes back as the tool's result;
// - the person asks: a message that starts with `/name` loads that skill for the chat as a hidden note after it.
// Nothing goes into the chat's system prompt, so the start of the prompt (and the engine's cache) stays the same.
//
// Built-in skills ship in crates/brain/skills/ (MAP.md there has the file format). A file in <home>/skills/ (beside plugins) with the
// same name replaces a built-in one; a new name adds one.

use crate::Home;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The settings.json switch.
pub const SWITCH: &str = "skills";
/// The model's tool.
pub const TOOL: &str = "use_skill";

/// The skills Lightsmith ships, in brain/skills/.
const BUILT_IN: &[&str] = &[
    include_str!("../skills/chat.md"),
    include_str!("../skills/coding.md"),
    include_str!("../skills/research.md"),
    include_str!("../skills/review.md"),
    include_str!("../skills/spreadsheets.md"),
    include_str!("../skills/pictures.md"),
    include_str!("../skills/housekeeping.md"),
    include_str!("../skills/seeing.md"),
    include_str!("../skills/routine.md"),
    include_str!("../skills/math.md"),
    include_str!("../skills/physics.md"),
    include_str!("../skills/chemistry.md"),
    include_str!("../skills/biology.md"),
    include_str!("../skills/engineering.md"),
    include_str!("../skills/model-work.md"),
    include_str!("../skills/walk-through.md"),
    include_str!("../skills/extract-facts.md"),
];

/// A file bigger than this in the skills folder is skipped.
const MAX_FILE: u64 = 64 * 1024;
/// A skill's text is cut here, so one file can't fill the chat memory.
const MAX_BODY: usize = 6000;

#[derive(Debug, Clone, PartialEq)]
pub struct Skill {
    /// What `/name` and use_skill call it: lower case letters, digits and dashes.
    pub name: String,
    /// Other names `/name` takes (front matter `also:`, comma separated).
    pub also: Vec<String>,
    pub title: String,
    /// The job it loads with by itself (a job id from models.rs JOBS, or "routine"); none for a topic skill.
    pub job: Option<String>,
    /// One line: what it is for.
    pub description: String,
    pub body: String,
}

/// Whether skills are switched on. Off by default.
pub fn on(cfg: &Value) -> bool {
    cfg.get(SWITCH) == Some(&Value::Bool(true))
}

fn good_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A skill file: front matter between `---` lines (name, title, description; job and also when they apply), then the
/// text. None when the front matter or the name is missing or malformed.
pub fn parse(text: &str) -> Option<Skill> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    let (head, body) = (&rest[..end], &rest[end + 4..]);
    let body = body.strip_prefix('\n').unwrap_or(body).trim();
    let field = |k: &str| head.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix(':')).map(|v| v.trim().to_string())).filter(|v| !v.is_empty());
    let name = field("name")?.to_ascii_lowercase();
    if !good_name(&name) || body.is_empty() {
        return None;
    }
    let also = field("also").map(|a| a.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| good_name(x) && *x != name).collect()).unwrap_or_default();
    let body: String = body.chars().take(MAX_BODY).collect();
    Some(Skill { title: field("title").unwrap_or_else(|| name.clone()), job: field("job"), description: field("description").unwrap_or_default(), also, name, body })
}

/// Where your own skills go: the skills folder in Lightsmith's home, beside plugins.
pub fn folder(home: &Home) -> PathBuf {
    home.agent_dir.join("skills")
}

fn read_folder(dir: &Path) -> Vec<Skill> {
    let Ok(list) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = list.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))).collect();
    files.sort();
    files.iter().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE)).filter_map(|p| std::fs::read_to_string(p).ok()).filter_map(|t| parse(&t)).collect()
}

/// The built-in skills only (what ships, whatever is in your skills folder).
pub fn all_built_in() -> Vec<Skill> {
    BUILT_IN.iter().map(|t| parse(t).expect("a built-in skill parses")).collect()
}

/// A built-in skill's whole file, by its name.
pub fn built_in_file(name: &str) -> Option<&'static str> {
    BUILT_IN.iter().copied().find(|t| parse(t).is_some_and(|s| s.name == name))
}

/// Every skill: the built-in ones, each replaced by your own of the same name, then your new ones; by name.
pub fn all(home: &Home) -> Vec<Skill> {
    let mut out: Vec<Skill> = BUILT_IN.iter().map(|t| parse(t).expect("a built-in skill parses")).collect();
    for s in read_folder(&folder(home)) {
        match out.iter_mut().find(|x| x.name == s.name) {
            Some(x) => *x = s,
            None => out.push(s),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// A skill by its name or one of its other names (any case).
pub fn find<'a>(skills: &'a [Skill], name: &str) -> Option<&'a Skill> {
    let n = name.trim().trim_start_matches('/').to_ascii_lowercase();
    skills.iter().find(|s| s.name == n).or_else(|| skills.iter().find(|s| s.also.contains(&n)))
}

/// The job's own skill, when skills are on and the job has one.
pub fn for_job(cfg: &Value, home: &Home, job: &str) -> Option<Skill> {
    if !on(cfg) {
        return None;
    }
    all(home).into_iter().find(|s| s.job.as_deref() == Some(job))
}

/// The job's own skill as it goes after the job's other instructions; "" when there is none.
pub fn job_note(cfg: &Value, home: &Home, job: &str) -> String {
    for_job(cfg, home, job).map(|s| format!("How to work on this job (skill: {}):\n{}", s.title, s.body)).unwrap_or_default()
}

/// use_skill: the skills that load by the model's choice (those with no job), one line each. None when skills are off
/// or there are none.
pub fn tool(cfg: &Value, home: &Home) -> Option<Value> {
    if !on(cfg) {
        return None;
    }
    let topics: Vec<Skill> = all(home).into_iter().filter(|s| s.job.is_none()).collect();
    if topics.is_empty() {
        return None;
    }
    let lines: Vec<String> = topics.iter().map(|s| if s.description.is_empty() { s.name.clone() } else { format!("{}: {}", s.name, s.description) }).collect();
    let names: Vec<&str> = topics.iter().map(|s| s.name.as_str()).collect();
    Some(json!({
        "type": "function",
        "function": {
            "name": TOOL,
            "description": format!("Load a skill: short instructions on how to work on one kind of job. Load the one that fits before you start the job; a skill loaded earlier in this chat is still in force. Skills: {}.", lines.join("; ")),
            "parameters": { "type": "object", "properties": { "name": { "type": "string", "description": "Which skill", "enum": names } }, "required": ["name"] }
        }
    }))
}

/// use_skill's answer: the skill's text, or the list of names when there is no such skill.
pub fn tool_answer(home: &Home, name: &str) -> Result<String, String> {
    let skills = all(home);
    match find(&skills, name) {
        Some(s) => Ok(format!("Skill \"{}\" loaded. Follow it for this job:\n{}", s.title, s.body)),
        None => Err(format!("Error: there is no skill named \"{}\". Skills: {}.", name.trim(), skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

/// `/name` at the start of a message, when skills are on and a skill has that name: the hidden note that loads it.
pub fn forced_note(cfg: &Value, home: &Home, text: &str) -> Option<String> {
    if !on(cfg) {
        return None;
    }
    let word = text.trim_start().strip_prefix('/')?.split(char::is_whitespace).next().unwrap_or("");
    if !good_name(&word.to_ascii_lowercase()) {
        return None;
    }
    let skills = all(home);
    let s = find(&skills, word)?;
    Some(format!("The user typed /{word}, which loads the skill \"{}\" for this chat. Follow it:\n{}", s.title, s.body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(dir: &Path) -> Home {
        Home { config_file: dir.join("config.json"), agent_dir: dir.to_path_buf(), inn_dir: dir.join("inn"), data_dir: dir.join("inn").join("bob") }
    }
    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-skills-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    const ON: fn() -> Value = || json!({ "skills": true });

    #[test]
    fn every_built_in_skill_parses_with_a_unique_name_and_a_line_on_what_it_is_for() {
        let d = temp("built");
        let all = all(&home(&d));
        assert_eq!(all.len(), BUILT_IN.len());
        let mut names: Vec<&str> = all.iter().flat_map(|s| std::iter::once(s.name.as_str()).chain(s.also.iter().map(String::as_str))).collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "names and other names are unique");
        for s in &all {
            assert!(!s.description.is_empty() && !s.description.contains('\n'), "{}", s.name);
            assert!(s.body.len() < 2500, "{} stays short", s.name);
            // House rules: no emoji, and the app's old name stays out.
            assert!(s.body.chars().chain(s.description.chars()).all(|c| (c as u32) < 0x2000), "{} has no emoji or symbols", s.name);
            assert!(!s.body.contains("Bob"), "{}", s.name);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn each_job_has_its_skill_and_the_topics_have_none() {
        let d = temp("jobs");
        let h = home(&d);
        for job in ["bob", "tinker", "scout", "reviewer", "ledger", "painter", "housekeeping", "eyes", "routine"] {
            assert!(for_job(&ON(), &h, job).is_some(), "{job}");
            // The jobs named here are real (models.rs JOBS), apart from a routine's brain step.
            assert!(job == "routine" || job == crate::library_facts::JOB || crate::models::JOBS.iter().any(|j| j.0 == job), "{job}");
        }
        let all = all(&h);
        for t in ["math", "physics", "chemistry", "biology", "engineering", "model-work", "walk-through"] {
            assert_eq!(find(&all, t).unwrap().job, None, "{t}");
        }
        assert_eq!(find(&all, "/LEAN").unwrap().name, "math");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn nothing_loads_while_the_switch_is_off() {
        let d = temp("off");
        let h = home(&d);
        for cfg in [json!({}), json!({ "skills": "yes" }), json!({ "skills": false })] {
            assert_eq!(for_job(&cfg, &h, "bob"), None);
            assert_eq!(job_note(&cfg, &h, "bob"), "");
            assert_eq!(tool(&cfg, &h), None);
            assert_eq!(forced_note(&cfg, &h, "/math prove it"), None);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_tool_lists_the_topic_skills_one_line_each_and_answers_with_the_text() {
        let d = temp("tool");
        let h = home(&d);
        let t = tool(&ON(), &h).unwrap();
        let names: Vec<&str> = t["function"]["parameters"]["properties"]["name"]["enum"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(names, ["biology", "chemistry", "engineering", "math", "model-work", "physics", "walk-through"]);
        let desc = t["function"]["description"].as_str().unwrap();
        assert!(desc.contains("math: Proofs that Lean checks"), "{desc}");
        assert!(!desc.contains("review"), "job skills load by themselves, so they aren't offered: {desc}");
        let a = tool_answer(&h, "math").unwrap();
        assert!(a.starts_with("Skill \"Math and Lean proofs\" loaded.") && a.contains("sorry"), "{a}");
        let e = tool_answer(&h, "astrology").unwrap_err();
        assert!(e.starts_with("Error: there is no skill named \"astrology\". Skills: biology, chat,"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_slash_name_at_the_start_loads_that_skill_only() {
        let d = temp("slash");
        let h = home(&d);
        let n = forced_note(&ON(), &h, "  /lean prove that 2 + 2 = 4").unwrap();
        assert!(n.starts_with("The user typed /lean, which loads the skill \"Math and Lean proofs\" for this chat."), "{n}");
        let n = forced_note(&ON(), &h, "/review").unwrap();
        assert!(n.contains("Reviewing work"), "a job's skill can be asked for too: {n}");
        for text in ["/astrology tonight", "please /math", "/ math", "/", "path /usr/bin", "//math"] {
            assert_eq!(forced_note(&ON(), &h, text), None, "{text}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn your_own_file_replaces_a_built_in_skill_or_adds_one() {
        let d = temp("own");
        let h = home(&d);
        let f = folder(&h);
        std::fs::create_dir_all(&f).unwrap();
        std::fs::write(f.join("review.md"), "---\r\nname: review\r\ntitle: My review\r\njob: reviewer\r\ndescription: Mine.\r\n---\r\nCheck the totals twice.\r\n").unwrap();
        std::fs::write(f.join("astro.md"), "\u{feff}---\nname: Astronomy\ndescription: Sky work.\n---\nGive coordinates in J2000.\n").unwrap();
        std::fs::write(f.join("broken.md"), "no front matter").unwrap();
        std::fs::write(f.join("noname.md"), "---\ntitle: x\n---\ntext\n").unwrap();
        std::fs::write(f.join("big.md"), format!("---\nname: big\n---\n{}", "x".repeat(70_000))).unwrap();
        std::fs::write(f.join("notes.txt"), "---\nname: txt\n---\nnot a skill file\n").unwrap();
        let all = all(&h);
        assert_eq!(all.len(), BUILT_IN.len() + 1);
        assert_eq!(job_note(&ON(), &h, "reviewer"), "How to work on this job (skill: My review):\nCheck the totals twice.");
        let a = find(&all, "astronomy").unwrap();
        assert_eq!((a.title.as_str(), a.job.as_deref()), ("astronomy", None));
        assert!(tool(&ON(), &h).unwrap()["function"]["description"].as_str().unwrap().contains("astronomy: Sky work."));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_chat_runs_use_skill_as_a_look_only_tool() {
        use crate::agent::{run_tools, tools, Can, Env, Os};
        let d = temp("run");
        let e = Env { cfg: ON(), home: home(&d), os: Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
        let c = run_tools::Ctx { env: &e, today: String::new(), now: 0, web: None, emit: None, notes_project: String::new(), session: String::new(), trail: None };
        let a = run_tools::run(&c, TOOL, &json!({ "name": "engineering" })).unwrap().unwrap();
        assert!(a.starts_with("Skill \"Engineering\" loaded."), "{a}");
        assert!(run_tools::run(&c, TOOL, &json!({ "name": "nope" })).unwrap().is_err());
        assert_eq!(run_tools::summary(TOOL, &json!({ "name": "engineering" })).unwrap(), "skill: engineering");
        assert!(run_tools::is_look(TOOL));
        // The call check finds its schema (Bob's toolbox doesn't hold it), and not while Skills is off.
        assert_eq!(tools::schema_for(&e, TOOL).unwrap().unwrap()["function"]["name"], TOOL);
        let off = Env { cfg: json!({}), ..e.clone() };
        assert_eq!(tools::schema_for(&off, TOOL).unwrap(), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_long_skill_is_cut() {
        let s = parse(&format!("---\nname: long\n---\n{}", "y".repeat(9000))).unwrap();
        assert_eq!(s.body.len(), MAX_BODY);
    }
}
