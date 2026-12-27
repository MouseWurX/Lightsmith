// The tool list a step offers (brain-prompting.js offTools, usable, toolSchemas and frontDeskTools; toolbox.js
// groupsFor, guessGroups, toolboxPrompt, fillUseTools, tidySchema and use_tools; tool-sets.js; more-tools.js;
// hands-settings.js toolsOff) and the "More you CAN do" line that goes with it.
//
// Every tool's schema, every group (its words, what use_tools says about it, its tools) and the Hands' tool lists come
// from Bob's source through tests/prompts/gen-toolbox.mjs (toolbox.json, generated; do not edit by hand). The schemas
// that Bob words from the settings when he reads them (the projects, the gap fixes, quick notes, Python in the
// sandbox, the saved web services, the memory switches) are worded here the same way. tests/golden/toolbox.json holds
// Node's answers on 22 sets of settings on all three systems, and agent::tools's test compares them.

use super::{jsre, unsupported, who, Built, Env, Os};
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::OnceLock;

pub(crate) fn data() -> &'static Value {
    static D: OnceLock<Value> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(include_str!("toolbox.json")).expect("toolbox.json is valid JSON"))
}

/// run_code's schema: the Models project's lesson contract (Bob app/model-lab/science/tools.json, version 1), sent word
/// for word. Lightsmith's own tool, so not in the generated toolbox.json.
fn run_code_schema() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(include_str!("run_code.json")).expect("run_code.json is valid JSON"))
}

/// find_files' schema: Lightsmith's own tool (Instant file search, file_index), so not in the generated toolbox.json.
fn find_files_schema() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(include_str!("find_files.json")).expect("find_files.json is valid JSON"))
}

/// walk_me_through's schema (walk.rs; Bob's, newer than the generated toolbox.json).
fn walk_schema() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(include_str!("walk_me_through.json")).expect("walk_me_through.json is valid JSON"))
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// toolbox.js CORE, in the order Node offers them.
fn core() -> Vec<String> {
    strs(&data()["core"])
}

/// hands-settings.js handsOs for this computer.
fn os_key(os: Os) -> &'static str {
    match os {
        Os::Win => "win",
        Os::Mac => "mac",
        Os::Linux => "linux",
    }
}

/// A tool's schema as Bob holds it for this computer, before the settings word it: {{USER}} and {{HOME}} still in.
pub fn raw_schema_on(os: Os, name: &str) -> Option<&'static Value> {
    // The Lab's tools are Lightsmith's own (lab_tools.json), so not in the generated toolbox.json.
    if let Some(s) = super::lab_tools::schema(name) {
        return Some(s);
    }
    if name == "run_code" {
        return Some(run_code_schema());
    }
    if name == "find_files" {
        return Some(find_files_schema());
    }
    if name == "ask_head" {
        return Some(crate::chat_heads::ask_schema());
    }
    if name == super::walk::TOOL {
        return Some(walk_schema());
    }
    let d = data();
    if os != Os::Win {
        if let Some(s) = d["bySystem"][os_key(os)].get(name) {
            return Some(s);
        }
    }
    d["schemas"].get(name)
}

/// Every tool name the toolbox holds, plus Lightsmith's own (for loop-help.js nearName).
pub fn all_names() -> Vec<String> {
    let mut n: Vec<String> = data()["schemas"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    for extra in ["run_code", "find_files", "ask_head", super::walk::TOOL, "lookup", crate::skills::TOOL] {
        if !n.iter().any(|x| x == extra) {
            n.push(extra.to_string());
        }
    }
    for l in super::lab_tools::NAMES {
        if !n.iter().any(|x| x == l) {
            n.push(l.to_string());
        }
    }
    n
}

/// A tool's schema on Windows, as Bob's source writes it ({{USER}} and {{HOME}} still in).
pub fn raw_schema(name: &str) -> Option<&'static Value> {
    raw_schema_on(Os::Win, name)
}

fn on(cfg: &Value, p: &str) -> bool {
    cfg.pointer(p) == Some(&Value::Bool(true))
}

/// more-tools.js toolOn (gapOn for the gap fixes).
fn tool_on(cfg: &Value, k: &str) -> bool {
    super::self_help::tool_on(cfg, k)
}

fn props(s: &mut Value) -> &mut Map<String, Value> {
    s["function"]["parameters"]["properties"].as_object_mut().expect("a schema has properties")
}

/// A map with `key` put in just before `before` (or at the end), as a JS object literal with a spread in that place.
fn insert_before(m: &mut Map<String, Value>, before: Option<&str>, key: &str, v: Value) {
    let old = std::mem::take(m);
    let mut put = Some(v);
    for (k, x) in old {
        if before == Some(k.as_str()) {
            if let Some(v) = put.take() {
                m.insert(key.to_string(), v);
            }
        }
        m.insert(k, x);
    }
    if let Some(v) = put {
        m.insert(key.to_string(), v);
    }
}

fn str_prop(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

/// The names of the user's projects (Object.keys(cfg.projects || {})).
fn project_names(cfg: &Value) -> Vec<Value> {
    match cfg.get("projects") {
        Some(Value::Object(m)) => m.keys().map(|k| json!(k)).collect(),
        _ => Vec::new(),
    }
}

/// A tool's schema as Bob reads it right now: the schema getters that word it from the settings, and the lists the
/// settings fill in when the tools are made. {{USER}} and {{HOME}} still in. Some Node words need what is on the disk
/// (the tools Bob made); those are refused by name.
pub fn schema_for(env: &Env, name: &str) -> Built<Option<Value>> {
    let Some(base) = raw_schema_on(env.os, name) else {
        // Lightsmith's own tools, which Bob's toolbox doesn't hold: without these the call check refused them.
        return Ok(match name {
            "lookup" => lookup_tool(env),
            crate::skills::TOOL => crate::skills::tool(&env.cfg, &env.home).map(|t| tidy_schema(&t)),
            _ => None,
        });
    };
    let cfg = &env.cfg;
    let mut s = base.clone();
    match name {
        "ask_head" => {
            let ids = crate::chat_heads::askable(cfg, env.machine.as_ref()).iter().map(|h| json!(h.id)).collect();
            props(&mut s)["who"]["enum"] = Value::Array(ids);
        }
        "search_files" | "code_map" | "git_look" => {
            props(&mut s)["project"]["enum"] = Value::Array(project_names(cfg));
        }
        "remember" => {
            // tools.js remember: the forget action (gap fix), a project for "Relevant memories only", keep for
            // "Expiring memories".
            let forget = tool_on(cfg, "forgetMemory");
            let recall = on(cfg, "/memoryRecall");
            if forget {
                s["function"]["description"] = json!("Save a lasting fact about {{USER}}, like a preference or a plan (never secrets or passwords), or forget one memory line when {{USER}} asks (action forget).");
                let p = props(&mut s);
                insert_before(p, Some("fact"), "action", json!({ "type": "string", "description": "add (default) or forget", "enum": ["add", "forget"] }));
                p["fact"]["description"] = json!("add: one short sentence. forget: the memory line, or the words {{USER}} used for it.");
            }
            if recall {
                let banks: Vec<String> = project_names(cfg).iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                let list = if banks.is_empty() { String::new() } else { format!(" ({})", banks.join(", ")) };
                props(&mut s).insert("project".into(), str_prop(&format!("Only for a fact about one project: its name{list}. Leave out for anything general.")));
            }
            if on(cfg, "/memoryExpiry") {
                props(&mut s).insert("keep".into(), str_prop("Only when {{USER}} says how long: day, week, month, \"3 days\", or a date (YYYY-MM-DD). Leave out to keep it."));
            }
        }
        "reminders" => {
            // cfg.moreTools?.repeatReminders === true, read as saved (not through toolOn).
            if on(cfg, "/moreTools/repeatReminders") {
                s["function"]["description"] = json!("Set, list or cancel a reminder. Bob pops up at the time, while the PC is on. A reminder can repeat.");
                let p = props(&mut s);
                p["time"]["description"] = json!("add: local time, YYYY-MM-DDTHH:mm. For a repeating one, the first time.");
                insert_before(p, Some("id"), "every", json!({ "type": "string", "description": "add, only to repeat: day, weekday, weekend, week, 2 weeks, month or year. \"Every Monday at 9\" = the next Monday 09:00 and week.", "enum": ["day", "weekday", "weekend", "week", "2 weeks", "month", "year"] }));
            }
        }
        "save_spreadsheet" if tool_on(cfg, "realXlsx") => {
            s = json!({ "type": "function", "function": { "name": "save_spreadsheet", "description": "Save a table as an Excel (.xlsx) or CSV file: in the ledger folder, or where {{USER}} asks. Never overwrites.", "parameters": { "type": "object", "properties": {
                "name": str_prop("Short file name, like monthly-bills."),
                "csv": str_prop("The table as CSV text, header row first. A cell starting with = is a formula."),
                "format": { "type": "string", "description": "xlsx or csv. Default: what {{USER}} asked for, else csv.", "enum": ["xlsx", "csv"] },
                "path": str_prop("Optional: where {{USER}} asked, a full path ending in .xlsx or .csv, or a folder like their Desktop.")
            }, "required": ["name", "csv"] } } });
        }
        "bob_help" if tool_on(cfg, "ownHelpFiles") => {
            let d = s["function"]["description"].as_str().unwrap_or("").to_string();
            s["function"]["description"] = json!(format!("{d} This is your own Help, not {{{{USER}}}}'s. When {{{{USER}}}} names a help, guide, manual, readme or settings file of their own, or one sits in their folders, read that file with read_file (or find it with search_files) instead."));
        }
        "make_image" if tool_on(cfg, "pictureFromFile") => {
            let p = props(&mut s);
            let d = p["reference"]["description"].as_str().unwrap_or("").to_string();
            p["reference"]["description"] = json!(format!("{}, or the full path of a picture in {{{{USER}}}}'s folders.", d.trim_end_matches('.')));
        }
        "file_hands" => {
            // hands-files.js fileActions: the gap-fix actions while their switches are on.
            let mut acts = strs(&s["function"]["parameters"]["properties"]["action"]["enum"]);
            let extra: Vec<&str> = [("make_folder", "makeFolders"), ("read_only", "readOnlyFiles"), ("writable", "readOnlyFiles"), ("print", "printFiles")].into_iter().filter(|(_, k)| tool_on(cfg, k)).map(|(a, _)| a).collect();
            if !extra.is_empty() {
                let parts: Vec<&str> = [(extra.contains(&"make_folder"), "make_folder (paths: the new folders)"), (extra.contains(&"read_only"), "read_only and writable (files)"), (extra.contains(&"print"), "print (default printer, no undo)")].into_iter().filter(|x| x.0).map(|x| x.1).collect();
                let d = s["function"]["description"].as_str().unwrap_or("").to_string();
                s["function"]["description"] = json!(format!("{d} Also: {}.", parts.join("; ")));
                acts.extend(extra.iter().map(|a| a.to_string()));
                props(&mut s)["action"]["enum"] = json!(acts);
            }
        }
        "run_in_sandbox" if on(cfg, "/moreTools/python") => {
            s = json!({ "type": "function", "function": { "name": "run_in_sandbox", "description": "Work something out exactly with a few lines of JavaScript or Python in a locked sandbox: sums, money, dates, units, counting, sorting, patterns, tables of data, statistics. No files, internet or programs; 30 seconds.", "parameters": { "type": "object", "properties": {
                "code": { "type": "string", "description": "JavaScript: the body of async function run(input), ending in return. Python: a script; set result = the answer (the input is in data)." },
                "language": { "type": "string", "enum": ["javascript", "python"], "description": "Default javascript. Python has its standard library (statistics, decimal, fractions, datetime, csv, json, re), no numpy." },
                "input": { "type": "object", "description": "Optional: data the code reads as input (Python: data)." }
            }, "required": ["code"] } } });
        }
        "call_api" => {
            // web-api.js servicesOf: the services as saved.
            let names: Vec<String> = cfg.pointer("/moreTools/apis").and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(x.get("name"))).collect()).unwrap_or_default();
            if !names.is_empty() {
                let d = s["function"]["description"].as_str().unwrap_or("").to_string();
                s["function"]["description"] = json!(format!("{d} Saved: {}.", names.join(", ")));
            }
        }
        "notice_board" if on(cfg, "/quickNotes") => {
            // notes.js withNotes: quick notes ride on the notice board (Quick notes, and Auto notes on top).
            let smart = on(cfg, "/smartNotes");
            let d = s["function"]["description"].as_str().unwrap_or("").to_string();
            let mut more = String::from(" With quick notes: note = write down what {{USER}} says \"note\", \"jot down\" or \"write down\" about, in their words, at once (not a to-do); notes = list them, or find by words or a #tag in content; unnote = take one away (number, and a few of its words in content).");
            if smart {
                more.push_str(" Also note things yourself (action note, noticed true) when the chat shows something {{USER}} will want later: a decision, a number, a date, a plan, a name, a link, an idea of theirs. One short line each, only what's worth keeping (not small talk, not what's already noted, never passwords or keys). A lasting fact about {{USER}} themselves goes to remember instead. Each time, end your reply with \"Noted: <the note>\".");
            }
            s["function"]["description"] = json!(format!("{d}{more}"));
            let p = props(&mut s);
            let mut acts = p["action"]["enum"].as_array().cloned().unwrap_or_default();
            acts.extend(["note", "notes", "unnote"].map(|a| json!(a)));
            p["action"]["description"] = json!("read, add, done, write, note, notes or unnote");
            p["action"]["enum"] = Value::Array(acts);
            let c = p["content"]["description"].as_str().unwrap_or("").to_string();
            p["content"]["description"] = json!(format!("{c} note: the note (keep #tags). notes: words or a #tag to find, or empty for all. unnote: a few words of it."));
            p.insert("number".into(), json!({ "type": "integer", "description": "unnote: its number from notes." }));
            if smart {
                p.insert("noticed".into(), json!({ "type": "boolean", "description": "note: true when you noted it on your own, not because {{USER}} asked." }));
            }
        }
        "use_my_tool" => return Ok(Some(super::maker_hand::use_schema(cfg, s))),
        _ => {}
    }
    Ok(Some(s))
}

/// A brain family's tool set (tool-sets.js): the tools it doesn't get, tools worded for it, and how many of the
/// chat's next messages an added group stays for (None: toolbox.js STICKY_TURNS).
pub struct ToolSet {
    pub hide: &'static [&'static str],
    pub words: &'static [(&'static str, &'static str)],
    pub sticky: Option<u32>,
}

/// tool-sets.js SETS. Every Qwen family uses Bob's wording less two helpers; Qwen 4 (Dec 7 2026) takes the Qwen set,
/// as its tool calls are read by the engine in the same forms. GPT-OSS keeps Bob's wording but for list_folder and
/// search_files, leaves out ask_specialist and mcp_tools, and keeps an added group one message.
///
/// Sessions are ported (auto_session.rs), so pick_session goes to every family but Qwen, as in Bob. The specialist
/// hats are ported (Dec 20 2026).
pub fn tool_set(family: Option<&str>) -> ToolSet {
    match family {
        Some(f) if f.starts_with("qwen") => ToolSet { hide: &["ask_specialist", "pick_session"], words: &[], sticky: None },
        Some("gpt-oss") => ToolSet {
            hide: &["ask_specialist", "mcp_tools"],
            words: &[
                ("list_folder", "List the files in a folder. Home is {{HOME}}. Words inside files: search_files."),
                ("search_files", "Find words inside {{USER}}'s files: projects, or a folder. Gives file and line. A folder's files: list_folder."),
            ],
            sticky: Some(1),
        },
        _ => ToolSet { hide: &[], words: &[], sticky: None },
    }
}

/// hands-settings.js handOn.
pub fn hand_on(env: &Env, id: &str) -> bool {
    crate::hands::hand_on(&env.cfg, id, os_key(env.os))
}

/// hands-settings.js freeOn: "Work without asking".
pub fn free_on(cfg: &Value) -> bool {
    on(cfg, "/hands/enabled") && on(cfg, "/hands/free") && !on(cfg, "/hands/held")
}

/// hands-settings.js toolsOff: the tools of the Hands that are off. A tool a Hand that is on also has stays (Undo),
/// and so does a tool a Hand that is on lists only for other systems (Node's own filter takes it back in).
fn hand_tools_off(env: &Env) -> Vec<String> {
    let mut off: Vec<String> = Vec::new();
    let mut kept: BTreeSet<String> = BTreeSet::new();
    let os = os_key(env.os);
    for (id, h) in data()["hands"].as_object().expect("hands") {
        if !hand_on(env, id) {
            off.extend(strs(&h["tools"]));
        } else {
            kept.extend(strs(&h["tools"]));
            kept.extend(strs(&h["shares"]));
            for (tool, where_) in h["toolsOnlyOn"].as_object().into_iter().flatten() {
                if !strs(where_).iter().any(|w| w == os) {
                    off.push(tool.clone());
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    off.into_iter().filter(|t| seen.insert(t.clone()) && !kept.contains(t)).collect()
}

/// brain-prompting.js offTools: the tools this computer can't use right now.
pub fn off_tools(env: &Env) -> Built<BTreeSet<String>> {
    let cfg = &env.cfg;
    let mut off: BTreeSet<String> = BTreeSet::new();
    let mut add = |names: &[&str]| off.extend(names.iter().map(|n| n.to_string()));
    if !env.can.workshop {
        add(&["workshop_list", "workshop_run"]);
    }
    if !offer_needed(env) {
        add(&["offer_setup"]);
    }
    // cloud.js cloudHelpers: a helper switched on with a key here (cloud_helpers.rs).
    if super::cloud_helpers::helpers(env).is_empty() {
        add(&["ask_cloud"]);
    }
    // tools.js: hire_brain only while a rental is in its slot (rental_run.rs).
    if !matches!(crate::rent::current_rental(cfg), Ok(Some(_))) {
        add(&["hire_brain"]);
    }
    if free_on(cfg) {
        add(&["ask_together"]);
    }
    if !on(cfg, "/planFirst") {
        add(&["show_plan"]);
    }
    if !on(cfg, "/webSearch") {
        add(&["web_search", "fetch_page"]);
    }
    if cfg.get("autoSession") == Some(&Value::Bool(false)) {
        add(&["pick_session"]);
    }
    if !super::quick::edit_own_on(cfg) {
        add(&["edit_my_message"]);
    }
    if !super::quick::sees_job_on(cfg) {
        add(&["look_at_job", "pass_note"]);
    }
    add(&["take_note"]);
    if !on(cfg, "/receipts") {
        add(&["spending_sheet"]);
    }
    if !(on(cfg, "/discord/enabled") && on(cfg, "/discord/mod/enabled")) {
        add(&["discord_mod"]);
    }
    if !on(cfg, "/docTools") {
        add(&["find_in_documents"]);
    }
    if !on(cfg, "/sandboxCode") {
        add(&["run_in_sandbox"]);
    }
    if !on(cfg, "/parts3d") {
        add(&["make_3d_part"]);
    }
    if !on(cfg, "/model3d") {
        add(&["make_3d_model"]);
    }
    if !super::howtos::on(cfg) {
        add(&["save_howto", "my_howtos"]);
    }
    // self-work.js: work_on_repo only with Work on repositories on and a code copy made (inn/own-code/<id>/.git).
    if !(on(cfg, "/selfWork/enabled") && !ready_repos(cfg).is_empty()) {
        add(&["work_on_repo"]);
    }
    for sw in data()["more"].as_array().expect("more") {
        if !tool_on(cfg, sw["key"].as_str().unwrap_or("")) {
            off.extend(strs(&sw["tools"]));
        }
    }
    off.extend(hand_tools_off(env));
    // A job from another Mesh device has only its own few tools (mesh_jobs.rs).
    if crate::mesh_jobs::guest_of(cfg).is_some() {
        off.extend(data()["schemas"].as_object().into_iter().flat_map(|o| o.keys()).filter(|t| !crate::mesh_jobs::may_use(cfg, t)).cloned());
    }
    if crate::chat_heads::of_turn(cfg).is_some() {
        off.extend(crate::chat_heads::NOT_FOR_HEADS.iter().map(|n| n.to_string()));
    }
    Ok(off)
}

/// One toolbox group as this computer has it: its id, what use_tools says about it, its tools Bob can use, and the
/// words that add it to a turn.
#[derive(Clone)]
struct Group {
    id: String,
    what: String,
    tools: Vec<String>,
    words: (String, String),
}

/// PICTURE_WHAT, in the group's tool order.
const PICTURE_WHAT: &[(&str, &str)] = &[("make_image", "make pictures"), ("make_video", "make video clips"), ("save_reference", "save reference pictures"), ("make_music", "make music"), ("make_sound", "make sound effects"), ("save_as", "save what you made as another file type (mp3, jpg...)"), ("workshop_run", "run ComfyUI workflows")];

/// brain-setup-offers.js notSetUp: a maker that isn't set up on this computer.
fn not_set_up(env: &Env, tool: &str) -> bool {
    match tool {
        "make_image" => !env.can.pictures,
        "make_video" => !env.can.video,
        "make_music" => !env.can.music,
        "make_sound" => !env.can.sfx,
        _ => false,
    }
}

/// self-work.js readyRepos: the repositories (Bob's own first) that have a code copy to work on.
pub fn ready_repos(cfg: &Value) -> Vec<(String, String)> {
    let Some(m) = cfg.as_object() else { return Vec::new() };
    let Some(inn) = cfg.get("innDir").and_then(Value::as_str).filter(|s| !s.is_empty()) else { return Vec::new() };
    crate::config::repos_of(m).into_iter().filter(|(id, _)| std::path::Path::new(inn).join("own-code").join(id).join(".git").exists()).collect()
}

/// self-work.js selfWorkWords: the group's words, plus the names of the user's repositories (3 letters or more).
fn self_work_words(cfg: &Value, base: (String, String)) -> (String, String) {
    let names: Vec<String> = crate::config::clean_repos(cfg.pointer("/selfWork/repos")).iter().filter_map(|r| r["name"].as_str()).filter(|n| js::len16(n) >= 3).map(|n| {
        n.chars().map(|c| if ".*+?^${}()|[]\\".contains(c) { format!("\\{c}") } else { c.to_string() }).collect::<String>()
    }).collect();
    if names.is_empty() {
        return base;
    }
    (format!("{}|\\b(?:{})\\b", base.0, names.join("|")), "i".into())
}

/// toolbox.js groupsFor: the groups with at least one tool Bob can use here, in Node's order.
fn groups_for(env: &Env, off: &BTreeSet<String>) -> Built<Vec<Group>> {
    let usable = |n: &str| raw_schema(n).is_some() && !off.contains(n);
    let d = data();
    let hands = d["hands"].as_object().expect("hands");
    let mut all: Vec<Group> = d["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|g| Group { id: g["id"].as_str().unwrap_or("").into(), what: g["what"].as_str().unwrap_or("").into(), tools: strs(&g["tools"]), words: (g["words"]["source"].as_str().unwrap_or("").into(), g["words"]["flags"].as_str().unwrap_or("").into()) })
        .map(|mut g| {
            if g.id == "selfwork" {
                g.words = self_work_words(&env.cfg, g.words.clone());
            }
            g
        })
        .collect();
    // The walk-through card's group (more-tools.js GROUP_TOOLS), just after the meeting group as in Bob.
    let at = all.iter().position(|g| g.id == "meeting").map_or(all.len(), |i| i + 1);
    all.insert(at, Group { id: super::walk::GROUP.into(), what: super::walk::GROUP_WHAT.into(), tools: vec![super::walk::TOOL.into()], words: (super::walk::GROUP_WORDS.into(), "i".into()) });
    // A shared tool (Undo) goes with this Hand's group while its own Hand is off.
    for (id, h) in hands {
        for t in strs(&h["shares"]) {
            let owner = hands.iter().find(|(_, x)| strs(&x["tools"]).contains(&t)).map(|(o, _)| o.clone());
            if let Some(owner) = owner {
                if hand_on(env, id) && !hand_on(env, &owner) {
                    if let Some(g) = all.iter_mut().find(|g| &g.id == id) {
                        g.tools.push(t.clone());
                    }
                    if let Some(g) = all.iter_mut().find(|g| g.id == owner) {
                        g.tools.retain(|x| x != &t);
                    }
                }
            }
        }
    }
    let cfg = &env.cfg;
    let mut out = Vec::new();
    for mut g in all {
        g.tools.retain(|n| usable(n));
        if g.tools.is_empty() {
            continue;
        }
        // The made tools, the connected apps and the tool packs are named in their groups (selftools.js makerWords,
        // mcp.js mcpWords in mcp_hand.rs group_words, toolpacks.js packsWords).
        // selftools.js makerWords: the made tools' names (and their words of 3 letters or more) wake the group too.
        if g.id == "maker" {
            let extra = super::maker_hand::words_extra(cfg);
            if !extra.is_empty() && g.words.0.ends_with(")\\b") {
                let at = g.words.0.len() - 3;
                g.words.0 = format!("{}|{}{}", &g.words.0[..at], extra.join("|"), &g.words.0[at..]);
            }
            // makerWhat: the made tools by name, at most 12.
            let mine = super::maker_hand::usable_names(cfg);
            if !mine.is_empty() {
                g.what = format!("{} ({})", g.what, mine.iter().take(12).cloned().collect::<Vec<_>>().join(", "));
            }
        }
        // toolpacks.js packsWords and packsWhat: the packs that are on, their tools and jobs, by name.
        if g.id == "packs" {
            let extra = super::packs_hand::words_extra(cfg);
            if !extra.is_empty() && g.words.0.ends_with(")\\b") {
                let at = g.words.0.len() - 3;
                g.words.0 = format!("{}|{}{}", &g.words.0[..at], extra.join("|"), &g.words.0[at..]);
            }
            let on = super::packs_hand::what_extra(cfg);
            if !on.is_empty() {
                g.what = format!("{} ({})", g.what, on.join(", "));
            }
        }
        let listed = match g.id.as_str() {
            _ => false,
        };
        if listed {
            return unsupported(format!("the {} group with things in its list (their names go in its words)", g.id));
        }
        if g.id == "mcp" {
            let (what, words) = super::mcp_hand::group_words(cfg);
            g.what = what;
            g.words = (words, "i".into());
        }
        if g.id == "pictures" {
            let named: Vec<&str> = g.tools.iter().filter_map(|n| PICTURE_WHAT.iter().find(|p| p.0 == n).map(|p| p.0)).collect();
            let say = |n: &&str| PICTURE_WHAT.iter().find(|p| p.0 == *n).map(|p| p.1).unwrap_or("");
            let not_yet: Vec<&str> = named.iter().filter(|n| not_set_up(env, n)).copied().collect();
            let ready: Vec<&str> = named.iter().filter(|n| !not_set_up(env, n)).copied().collect();
            let first = if not_yet.is_empty() { String::new() } else { format!("{} (not set up yet: calling {} offers to set it up)", not_yet.iter().map(say).collect::<Vec<_>>().join(", "), if not_yet.len() > 1 { "one" } else { "it" }) };
            let second = ready.iter().map(say).collect::<Vec<_>>().join(", ");
            g.what = [first, second].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        }
        out.push(g);
    }
    Ok(out)
}

/// toolbox.js groupsFor as meaningGroups reads it: each group this computer can use now, with what it is for.
pub fn usable_groups(env: &Env) -> Built<Vec<(String, String)>> {
    let off = off_tools(env)?;
    Ok(groups_for(env, &off)?.into_iter().map(|g| (g.id, g.what)).collect())
}

/// The tool groups of one turn: the ones this computer has, which of them are added (the user's words, "I can't"
/// and the end-of-turn checks add them, and use_tools), and what the answering brain's family hides.
#[derive(Clone)]
pub struct Groups {
    all: Vec<Group>,
    off: BTreeSet<String>,
    hide: &'static [&'static str],
    /// The family's own wording for some tools (tool-sets.js inSet).
    words: &'static [(&'static str, &'static str)],
    plan: bool,
    /// Lightsmith's Lab tools are offered at the front desk ("Lab tools in chat" on, `with_lab`).
    lab: bool,
    /// Lightsmith's run_code is offered at the front desk (Code sandbox on, `with_run_code`).
    run_code: bool,
    /// Lightsmith's find_files is offered after list_folder (Instant file search on, the default; `with_find_files`).
    find_files: bool,
    /// ask_head is offered with the core tools (a chat head is on and has its key, `with_heads`).
    heads: bool,
    /// The groups added so far, in the order they were added (Node's Set).
    pub loaded: Vec<String>,
}

impl Groups {
    /// brain-prompting.js startGroups: the groups the message's words add (toolbox.js guessGroups), then the groups
    /// this chat used in its last few messages (`sticky`, brain.stickyGroups).
    pub fn start(env: &Env, text: &str, family: Option<&str>, sticky: &[String]) -> Built<Groups> {
        let off = off_tools(env)?;
        let all = groups_for(env, &off)?;
        // "Send all tools" (allToolsOn): every group is loaded from the start, so every usable tool goes out and
        // use_tools isn't needed. (Node sends them in the tools' own order; here they come in group order.)
        let every = on(&env.cfg, "/allTools");
        let loaded: Vec<String> = all.iter().filter(|g| every || jsre::test(&g.words.0, &g.words.1, text)).map(|g| g.id.clone()).collect();
        // tool-sets.js toolSetsOn: toolSets false (or false for this family) uses Bob's own wording, hiding nothing.
        let fam_off = family.is_some_and(|f| env.cfg.pointer(&format!("/toolSets/{f}")) == Some(&Value::Bool(false)));
        let set = if env.cfg.get("toolSets") == Some(&Value::Bool(false)) || fam_off { ToolSet { hide: &[], words: &[], sticky: None } } else { tool_set(family) };
        let mut g = Groups { all, off, hide: set.hide, words: set.words, plan: on(&env.cfg, "/planFirst"), lab: false, run_code: false, find_files: false, heads: false, loaded };
        for id in sticky {
            if !g.loaded.contains(id) {
                g.loaded.push(id.clone());
            }
        }
        Ok(g)
    }
    /// brain-run-on.js: the groups the message means (meaning.rs, env.meaning_groups), added after the ones its words
    /// name, on a turn's first run only. Returns the ones that were new.
    pub fn add_meaning(&mut self, groups: &[String]) -> Vec<String> {
        let mut fresh = Vec::new();
        for g in groups {
            if !self.loaded.contains(g) && self.all.iter().any(|x| &x.id == g) {
                self.loaded.push(g.clone());
                fresh.push(g.clone());
            }
        }
        fresh
    }
    /// Lightsmith's deliberate difference (Models ask A2, docs/lab-tools.md): with "Lab tools in chat" (config.json
    /// `labChat`) on, the Lab's tools are offered right after the core tools, so a model taught them by the Models
    /// project's lessons finds them at once. With it off, nothing changes. Kept apart from `start` so the toolbox stays
    /// Node's word for word where the golden test compares it.
    pub fn with_lab(mut self, env: &Env) -> Groups {
        self.lab = on(&env.cfg, "/labChat");
        self
    }
    /// Lightsmith's deliberate difference (ask A1, docs/handoffs/run-code.md): with Code sandbox (sandboxCode) on,
    /// run_code is offered with the core tools in place of Bob's sandbox group (run_in_sandbox), so a model taught
    /// run_code by the Models project's lessons finds it at once. With it off, nothing changes. Kept apart from
    /// `start` so the toolbox stays Node's word for word where the golden test compares it.
    pub fn with_run_code(mut self, env: &Env) -> Groups {
        if on(&env.cfg, "/sandboxCode") {
            self.run_code = true;
            self.all.retain(|g| !g.tools.iter().any(|t| t == "run_in_sandbox"));
            self.loaded.retain(|id| self.all.iter().any(|g| &g.id == id));
            self.off.insert("run_in_sandbox".into());
        }
        self
    }
    /// Lightsmith's own: with Instant file search on (the default; `fileSearch: false` turns it off), find_files is
    /// offered right after list_folder. With it off, nothing changes. Kept apart from `start` for the same reason as
    /// `with_run_code`.
    pub fn with_find_files(mut self, env: &Env) -> Groups {
        self.find_files = crate::file_index::is_on(&env.cfg);
        self
    }
    /// head-talk.js ask_head: offered while a chat head can be asked (chat_heads.rs). Kept apart from `start` for the same
    /// reason as `with_run_code`.
    pub fn with_heads(mut self, env: &Env) -> Groups {
        self.heads = !crate::chat_heads::askable(&env.cfg, env.machine.as_ref()).is_empty();
        self
    }
    /// The groups this computer has, in Node's order.
    pub fn ids(&self) -> Vec<String> {
        self.all.iter().map(|g| g.id.clone()).collect()
    }
    /// Adds a group to this turn (ctx.loaded.add); a group this home doesn't have is left out, as Node's groupsFor check.
    pub fn add(&mut self, id: &str) {
        if self.all.iter().any(|g| g.id == id) && !self.loaded.iter().any(|g| g == id) {
            self.loaded.push(id.to_string());
        }
    }
    /// The groups not added yet.
    pub fn missing(&self) -> Vec<String> {
        self.all.iter().filter(|g| !self.loaded.contains(&g.id)).map(|g| g.id.clone()).collect()
    }
    /// The group a tool belongs to (toolbox.js groupOf), if any.
    pub fn group_of(&self, tool: &str) -> Option<String> {
        self.all.iter().find(|g| g.tools.iter().any(|t| t == tool)).map(|g| g.id.clone())
    }
    /// A group's tools, as use_tools names them.
    pub fn tools_of(&self, id: &str) -> Option<&[String]> {
        self.all.iter().find(|g| g.id == id).map(|g| g.tools.as_slice())
    }
    pub fn has(&self, id: &str) -> bool {
        self.loaded.iter().any(|g| g == id)
    }
    pub fn hides(&self, tool: &str) -> bool {
        self.hide.contains(&tool)
    }
    /// brain-prompting.js usable: a tool Bob has that isn't switched off.
    pub fn usable(&self, tool: &str) -> bool {
        if super::lab_tools::is_lab_tool(tool) {
            return self.lab;
        }
        if tool == "run_code" {
            return self.run_code;
        }
        if tool == "find_files" {
            return self.find_files;
        }
        if tool == "ask_head" {
            return self.heads;
        }
        raw_schema(tool).is_some() && !self.off.contains(tool)
    }
    /// toolbox.js toolboxPrompt: the groups not added yet, one line.
    pub fn toolbox_prompt(&self) -> String {
        let open: Vec<String> = self.all.iter().filter(|g| !self.loaded.contains(&g.id)).map(|g| format!("{} = {}", g.id, g.what)).collect();
        if open.is_empty() {
            return String::new();
        }
        format!("\n\nMore you CAN do: call use_tools with a group, then its tool. {}. Never say you can't do these.", open.join("; "))
    }
    /// The names frontDeskTools offers, before the schemas: the core, the added groups' tools, ask_together once a
    /// tool that asks on a card of its own is there, show_plan with Plan before big jobs.
    fn front_names(&self) -> Vec<String> {
        let mut names: Vec<String> = core();
        if self.find_files {
            let at = names.iter().position(|n| n == "list_folder").map_or(names.len(), |i| i + 1);
            names.insert(at, "find_files".into());
        }
        if self.lab {
            names.extend(super::lab_tools::NAMES.iter().map(|n| n.to_string()));
        }
        if self.run_code {
            names.push("run_code".into());
        }
        if self.heads {
            names.push("ask_head".into());
        }
        for g in &self.loaded {
            if let Some(t) = self.tools_of(g) {
                names.extend(t.iter().cloned());
            }
        }
        let checked = strs(&data()["checked"]);
        if names.iter().any(|n| checked.contains(n) && self.usable(n)) {
            names.push("ask_together".into());
        }
        if self.plan {
            names.push("show_plan".into());
        }
        let mut seen = BTreeSet::new();
        names.retain(|n| seen.insert(n.clone()));
        names
    }
    /// frontDeskTools: the core (less what is off or hidden), then use_tools naming the groups not added yet.
    pub fn front_desk_tools(&self, env: &Env) -> Built<Vec<Value>> {
        let names: Vec<String> = self.front_names().into_iter().filter(|n| n != "use_tools" && self.usable(n) && !self.hides(n)).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut list = tool_schemas_in(env, &refs, self.words)?;
        let open = self.missing();
        if !open.is_empty() {
            list.push(tidy_schema(&json!({
                "type": "function",
                "function": {
                    "name": "use_tools",
                    "description": format!("Add a group of tools you need for this job, then call them. Groups: {}.", open.join(", ")),
                    "parameters": { "type": "object", "properties": { "group": { "type": "string", "description": "Which group", "enum": open } }, "required": ["group"] }
                }
            })));
        }
        if let Some(t) = lookup_tool(env) {
            list.push(t);
        }
        // Lightsmith's skills (skills.rs): last of all, offered only with Skills on.
        if let Some(t) = crate::skills::tool(&env.cfg, &env.home) {
            list.push(tidy_schema(&t));
        }
        list.retain(|t| crate::mesh_jobs::may_use(&env.cfg, t["function"]["name"].as_str().unwrap_or("")));
        Ok(list)
    }
}

/// toolbox.js use_tools run: adds a group (the caller adds it to the turn's groups) and says what came. `loaded` is
/// the turn's groups before the call.
pub fn use_tools(env: &Env, group: Option<&Value>, loaded: &[String]) -> Built<String> {
    let off = off_tools(env)?;
    let groups = groups_for(env, &off)?;
    let given = if js::truthy(group) { js::string(group) } else { String::new() };
    let id = js::trim(&given.to_lowercase()).to_string();
    let Some(g) = groups.iter().find(|g| g.id == id) else {
        if data()["hands"].get(&id).is_some() && !hand_on(env, &id) {
            return Ok(crate::hands::hand_off_why(&env.cfg, &id, os_key(env.os)));
        }
        let names: Vec<&str> = groups.iter().map(|g| g.id.as_str()).collect();
        return Ok(format!("There is no group called {}. Groups you can add: {}.", if given.is_empty() { "(none)" } else { &given }, if names.is_empty() { "none".to_string() } else { names.join(", ") }));
    };
    // Nov 18: the Files Hand doesn't make new things; say where those are.
    let make_new = if id == "files" && groups.iter().any(|g| g.id == "documents") && !loaded.iter().any(|l| l == "documents") {
        " It doesn't make new files or folders: write_file (add the documents group) makes a new text file and any folders on the way to it. A script to run goes through the Run Hand (run)."
    } else {
        ""
    };
    Ok(format!("Added {id}: {}. Call the one you need now.{make_new}", g.tools.join(", ")))
}

/// use_tools's summary (the chip when a group is added).
pub fn use_tools_summary(group: Option<&Value>) -> String {
    let id = if js::truthy(group) { js::string(group) } else { String::new() };
    let id = js::trim(&id.to_lowercase()).to_string();
    data()["chip"].get(&id).and_then(Value::as_str).unwrap_or_else(|| data()["chipOther"].as_str().unwrap_or("")).to_string()
}

/// brain-prompting.js toolSchemas: each tool's schema with the user's name and the home folder filled in, tidied.
pub fn tool_schemas(env: &Env, names: &[&str]) -> Built<Vec<Value>> {
    tool_schemas_in(env, names, &[])
}

/// tool_schemas with a family's own wording for some tools (tool-sets.js inSet: only the description changes).
pub fn tool_schemas_in(env: &Env, names: &[&str], words: &[(&str, &str)]) -> Built<Vec<Value>> {
    // Node fills the name into the JSON text as it is, so a quote or backslash in it breaks the schema there. Here it
    // goes in escaped, like the home folder (a deliberate difference).
    let who = serde_json::to_string(&who(&env.cfg)).expect("a string serializes");
    let who = &who[1..who.len() - 1];
    let home = serde_json::to_string(&env.home_dir).expect("a string serializes");
    let home = &home[1..home.len() - 1];
    // tool-learn.js: with "Learn from tool errors" on, each tool carries what fixed it last time.
    let learned = super::tool_learn::on(&env.cfg).then(|| super::tool_learn::load(&env.home.data_dir));
    names
        .iter()
        .map(|n| {
            let Some(mut s) = schema_for(env, n)? else { return unsupported(format!("the {n} tool's schema")) };
            if let Some((_, line)) = words.iter().find(|(k, _)| k == n) {
                s["function"]["description"] = json!(line);
            }
            let text = serde_json::to_string(&s).expect("a schema serializes").replace("{{USER}}", who).replace("{{HOME}}", home);
            let filled: Value = serde_json::from_str(&text).expect("a filled schema is still JSON");
            // run_code goes out word for word as the lesson contract writes it, untidied.
            let mut out = if *n == "run_code" { filled } else { tidy_schema(&filled) };
            if let (Some(j), Some(d)) = (&learned, out.pointer("/function/description").and_then(Value::as_str).map(str::to_string)) {
                out["function"]["description"] = json!(format!("{d}{}", super::tool_learn::learned_line(j, n)));
            }
            Ok(out)
        })
        .collect()
}

/// toolbox.js tidySchema: no empty enum or required list, and "Optional:" dropped from a description's start.
pub fn tidy_schema(x: &Value) -> Value {
    match x {
        Value::Array(a) => Value::Array(a.iter().map(tidy_schema).collect()),
        Value::Object(o) => {
            let mut out = serde_json::Map::new();
            for (k, v) in o {
                if (k == "enum" || k == "required") && v.as_array().is_some_and(Vec::is_empty) {
                    continue;
                }
                if k == "description" {
                    if let Some(s) = v.as_str() {
                        out.insert(k.clone(), Value::String(tidy_optional(s)));
                        continue;
                    }
                }
                out.insert(k.clone(), tidy_schema(v));
            }
            Value::Object(out)
        }
        _ => x.clone(),
    }
}

/// s.replace(/^Optional(?:[:,] ?|\. )(\S)/, (_, c) => c.toUpperCase())
fn tidy_optional(s: &str) -> String {
    let Some(rest) = s.strip_prefix("Optional") else { return s.to_string() };
    let after = if let Some(r) = rest.strip_prefix(':').or_else(|| rest.strip_prefix(',')) {
        r.strip_prefix(' ').filter(|r| r.chars().next().is_some_and(|c| !c.is_whitespace())).unwrap_or(r)
    } else if let Some(r) = rest.strip_prefix(". ") {
        r
    } else {
        return s.to_string();
    };
    let mut chars = after.chars();
    match chars.next() {
        Some(c) if !c.is_whitespace() => format!("{}{}", c.to_uppercase(), chars.as_str()),
        _ => s.to_string(),
    }
}

/// solo-effort.js lookOnly: a tool whose name says it only looks.
pub fn look_only(name: &str) -> bool {
    const CHANGES: &[&str] = &["write", "edit", "save", "post", "add", "delete", "remove", "move", "copy", "rename", "make", "run", "send", "set", "schedule", "create", "update", "apply", "install", "sort", "convert", "pin", "forget", "remember", "take", "offer", "hire", "pick", "show", "ask", "discord", "spending", "work", "drive", "click", "type", "press"];
    const BOTH: &[&str] = &["notice_board", "reminders", "pass_note", "watch_page", "pack_job", "meeting_notes", "workshop_run", super::walk::TOOL];
    // Lightsmith's Lab tools say for themselves (lab_start and lab_stop change things; their words don't show it).
    if super::lab_tools::is_lab_tool(name) {
        return super::lab_tools::is_look(name);
    }
    !name.is_empty() && !BOTH.contains(&name) && !name.split('_').any(|w| CHANGES.contains(&w))
}

/// A specialist hat's tools (brain-hats.js wearHat's hatTools), less those switched off (brain-prompting.js
/// toolSchemas: run_command and run_recipe only with the Run Hand on, the web tools only with Web search on).
pub fn hat_tools(env: &Env, hat: &str) -> Built<Vec<Value>> {
    let names: &[&str] = match hat {
        "ledger" => &["save_spreadsheet", "read_file", "list_folder"],
        "scout" => &["web_search", "fetch_page"],
        "painter" => &["make_image", "make_video", "save_reference", "make_music", "make_sound", "make_3d_model", "workshop_list", "workshop_run"],
        "tinker" => &["list_folder", "code_map", "read_file", "search_files", "edit_file", "write_file", "web_search", "fetch_page", "run_command", "run_recipe"],
        _ => &[],
    };
    let off = off_tools(env)?;
    let usable: Vec<&str> = names.iter().copied().filter(|n| raw_schema(n).is_some() && !off.contains(*n)).collect();
    tool_schemas(env, &usable)
}

/// The reviewer copy's tools (brain-hats.js wearHat): it reads, never changes. The web tools only for his own review
/// with Effort on one brain (`solo`), and only with Web search on; the moot's reviewer never gets them.
pub fn reviewer_tools(env: &Env, solo: bool) -> Built<Vec<Value>> {
    if solo && on(&env.cfg, "/webSearch") {
        return tool_schemas(env, &["list_folder", "read_file", "search_files", "web_search", "fetch_page"]);
    }
    tool_schemas(env, &["list_folder", "read_file", "search_files"])
}

/// One setting Bob may offer to switch on (setup-offer.js switchFor).
pub struct Switch {
    pub key: String,
    pub name: String,
    /// The Hands are held on the chat page: the card points there instead.
    pub held: bool,
}

/// setup-offer.js SWITCH_KEYS through switchFor: web, the workshop, then each Hand this computer has that isn't on (a
/// Hand that is only a trial here is switched on in Settings alone).
pub fn switches_off(env: &Env) -> Vec<Switch> {
    let cfg = &env.cfg;
    let mut out = Vec::new();
    if !on(cfg, "/webSearch") {
        out.push(Switch { key: "web".into(), name: "Web search".into(), held: false });
    }
    if !on(cfg, "/workshop/enabled") {
        out.push(Switch { key: "workshop".into(), name: "Advanced workshop (ComfyUI)".into(), held: false });
    }
    let h = crate::hands::settings(cfg);
    let os = os_key(env.os);
    for (id, hand) in data()["hands"].as_object().expect("hands") {
        let here = hand["platforms"].as_array().is_none_or(|p| p.iter().any(|x| x == os));
        let trial = strs(&hand["trial"]).iter().any(|t| t == os);
        if !here || trial {
            continue;
        }
        let label = hand["label"].as_str().unwrap_or("");
        if h["held"] == true {
            out.push(Switch { key: format!("hand:{id}"), name: label.into(), held: true });
            continue;
        }
        if h["enabled"] == true && h[id.as_str()]["on"] == true {
            continue;
        }
        out.push(Switch { key: format!("hand:{id}"), name: format!("Let Bob use Hands, {label}"), held: false });
    }
    out
}

/// brain-setup-offers.js offerNeeded: hearing or a voice isn't set up, or a switch is off.
pub fn offer_needed(env: &Env) -> bool {
    !env.can.hearing || !env.can.voice || !switches_off(env).is_empty()
}

/// Bob's Hand tools (brain.js HAND_TOOLS), for the old-results check.
pub fn hand_tool(name: &str) -> bool {
    data()["hands"].as_object().expect("hands").values().any(|h| strs(&h["tools"]).iter().any(|t| t == name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Home;
    use std::path::Path;

    fn golden() -> Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("toolbox.json");
        serde_json::from_str(&std::fs::read_to_string(p).expect("tests/golden/toolbox.json").replace("\r\n", "\n")).expect("golden JSON")
    }

    fn env_of(c: &Value, home: &str, root: &Path) -> Env {
        let mut cfg = c["cfg"].clone();
        let o = cfg.as_object_mut().unwrap();
        o.entry("userName").or_insert(json!("Sam"));
        o.entry("models").or_insert(json!({ "bob": "qwen3.6:27b" }));
        o.entry("projects").or_insert(json!({}));
        // Node's cases leave Learn how-tos unset, which is off in Bob and on here (howtos.rs on): compare like for like.
        o.entry("howtos").or_insert(json!(false));
        // Bob's defaults for the two switches Lightsmith turns on when unset (quick.rs).
        o.entry("editOwn").or_insert(json!(false));
        o.entry("quickSeesJob").or_insert(json!(false));
        o.entry("guestChat").or_insert(json!(false));
        crate::agent::self_help::bob_more_tools(&mut cfg);
        let o = cfg.as_object_mut().unwrap();
        let d = root.to_string_lossy().to_string();
        o.insert("dataDir".into(), json!(d));
        o.insert("innDir".into(), json!(d));
        let can = &c["can"];
        let b = |k: &str| can[k] == true;
        Env {
            cfg,
            home: Home { config_file: root.join("config.json"), agent_dir: root.to_path_buf(), inn_dir: root.to_path_buf(), data_dir: root.to_path_buf() },
            os: Os::from_platform(c["platform"].as_str().unwrap()),
            home_dir: home.into(),
            ram_total: 0,
            ram_free: 0,
            can: super::super::Can { hearing: b("hearing"), pictures: b("pictures"), video: b("video"), edits: b("edits"), voice: b("voice"), music: b("music"), sfx: b("sfx"), workshop: b("workshop") },
            max_ctx: None,
            meaning_groups: Vec::new(),
            recalled: String::new(),
            machine: None,
        }
    }

    /// Node's offTools, groupsFor, guessGroups, frontDeskTools, toolboxPrompt, use_tools and every usable tool's
    /// schema on 22 sets of settings (tests/prompts/gen-toolbox.mjs), against these.
    #[test]
    fn the_toolbox_matches_node() {
        let g = golden();
        let home = g["home"].as_str().unwrap();
        let root = std::env::temp_dir().join(format!("ls-toolbox-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let shelf = g["schemas"].as_array().unwrap();
        let mut checked = 0;
        for c in g["cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let env = env_of(c, home, &root);
            let off = off_tools(&env).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(json!(off.iter().collect::<Vec<_>>()), c["off"], "{name}: offTools");
            // Bob 4ac3ae6 has no walk-through card yet (walk.rs).
            let groups: Vec<Group> = groups_for(&env, &off).unwrap().into_iter().filter(|g| g.id != crate::agent::walk::GROUP).collect();
            let got: Vec<Value> = groups.iter().map(|g| json!([g.id, g.what, g.tools])).collect();
            assert_eq!(Value::Array(got), c["groups"], "{name}: groupsFor");
            for pair in c["guesses"].as_array().unwrap() {
                let text = pair[0].as_str().unwrap();
                let gs = Groups::start(&env, text, Some("qwen3"), &[]).unwrap();
                let loaded = crate::agent::house::without_walk(&json!(gs.loaded));
                assert_eq!(loaded, pair[1], "{name}: guessGroups on {text:?}");
                checked += 1;
            }
            for f in c["fronts"].as_array().unwrap() {
                let mut gs = Groups::start(&env, "", Some("qwen3"), &[]).unwrap();
                gs.loaded = strs(&f["loaded"]);
                gs.loaded.push(crate::agent::walk::GROUP.into());
                let names: Vec<Value> = gs.front_desk_tools(&env).unwrap().iter().map(|s| s["function"]["name"].clone()).filter(|n| n != crate::agent::walk::TOOL).collect();
                assert_eq!(Value::Array(names), f["names"], "{name}: frontDeskTools with {}", f["loaded"]);
                assert_eq!(crate::agent::house::without_walk(&json!(gs.toolbox_prompt())), f["prompt"], "{name}: toolboxPrompt with {}", f["loaded"]);
                checked += 1;
            }
            for u in c["useTools"].as_array().unwrap() {
                let group = &u[0];
                let text = use_tools(&env, Some(group), &[]).unwrap();
                assert_eq!(crate::agent::house::without_walk(&json!(text)), u[1], "{name}: use_tools {group}");
                checked += 1;
            }
            let usable: Vec<String> = c["schemas"].as_array().unwrap().iter().map(|i| shelf[i.as_u64().unwrap() as usize]["function"]["name"].as_str().unwrap().to_string()).collect();
            let refs: Vec<&str> = usable.iter().map(String::as_str).collect();
            let got = tool_schemas(&env, &refs).unwrap();
            for (s, i) in got.iter().zip(c["schemas"].as_array().unwrap()) {
                // Bob's wording, with Lightsmith's deliberate changes (house.rs, such as no emoji in a reply).
                let want = &crate::agent::house::value_as_lightsmith(&shelf[i.as_u64().unwrap() as usize]);
                assert_eq!(serde_json::to_string(s).unwrap(), serde_json::to_string(want).unwrap(), "{name}: the schema of {}", want["function"]["name"]);
                checked += 1;
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        assert!(checked > 1500, "{checked} checks");
    }

    #[test]
    fn learn_how_tos_is_on_by_default() {
        let root = std::env::temp_dir().join(format!("ls-howtos-on-{}", std::process::id()));
        let mut c = json!({ "cfg": {}, "can": {}, "platform": "linux" });
        let mut env = env_of(&c, "/home/x", &root);
        env.cfg.as_object_mut().unwrap().remove("howtos");
        assert!(!off_tools(&env).unwrap().iter().any(|n| n == "save_howto"), "off only when switched off");
        let gs = Groups::start(&env, "", Some("qwen3"), &[]).unwrap();
        assert!(gs.toolbox_prompt().contains("howtos = "), "{}", gs.toolbox_prompt());
        c["cfg"]["howtos"] = json!(false);
        let env = env_of(&c, "/home/x", &root);
        assert!(off_tools(&env).unwrap().iter().any(|n| n == "save_howto"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn instant_file_search_offers_find_files_after_list_folder() {
        let g = golden();
        let home = g["home"].as_str().unwrap();
        let root = std::env::temp_dir().join(format!("ls-toolbox-ff-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let case = g["cases"].as_array().unwrap().iter().find(|c| c["name"] == "switches").unwrap();
        let mut env = env_of(case, home, &root);
        let names = |env: &Env| -> Vec<String> {
            let gs = Groups::start(env, "", Some("qwen3"), &[]).unwrap().with_find_files(env);
            gs.front_desk_tools(env).unwrap().iter().map(|s| s["function"]["name"].as_str().unwrap().to_string()).collect()
        };
        env.cfg["fileSearch"] = json!(false);
        let off = names(&env);
        assert!(!off.iter().any(|n| n == "find_files"));
        env.cfg.as_object_mut().unwrap().remove("fileSearch");
        let on = names(&env);
        let at = on.iter().position(|n| n == "list_folder").unwrap();
        assert_eq!(on[at + 1], "find_files");
        let mut rest = on.clone();
        rest.remove(at + 1);
        assert_eq!(rest, off, "nothing else changes");
        assert!(super::super::run_tools::is_look("find_files") && look_only("find_files"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lab_tools_in_chat_offers_the_lab_tools_after_the_core() {
        let g = golden();
        let home = g["home"].as_str().unwrap();
        let root = std::env::temp_dir().join(format!("ls-toolbox-lab-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let case = &g["cases"].as_array().unwrap()[0];
        let env = env_of(case, home, &root);
        let names = |e: &Env| -> Vec<String> {
            let gs = Groups::start(e, "", Some("qwen3"), &[]).unwrap().with_lab(e);
            gs.front_desk_tools(e).unwrap().iter().map(|s| s["function"]["name"].as_str().unwrap().to_string()).collect()
        };
        // Off (the default): Node's list, untouched.
        let off = names(&env);
        assert!(!off.iter().any(|n| super::super::lab_tools::is_lab_tool(n)));
        let plain: Vec<Value> = Groups::start(&env, "", Some("qwen3"), &[]).unwrap().front_desk_tools(&env).unwrap();
        assert_eq!(Groups::start(&env, "", Some("qwen3"), &[]).unwrap().with_lab(&env).front_desk_tools(&env).unwrap(), plain);
        // On: the six right after the core tools, and nothing else changes.
        let mut on_env = env.clone();
        on_env.cfg["labChat"] = json!(true);
        let on = names(&on_env);
        let at = on.iter().position(|n| n == "lab_status").unwrap();
        assert_eq!(&on[at..at + 6], super::super::lab_tools::NAMES);
        let mut rest = on.clone();
        rest.drain(at..at + 6);
        assert_eq!(rest, off);
        // Max's plan step keeps only the ones that read.
        let looks: Vec<&str> = super::super::lab_tools::NAMES.iter().copied().filter(|n| look_only(n)).collect();
        assert_eq!(looks, ["lab_status", "lab_form", "lab_report"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn code_sandbox_offers_run_code_at_the_front_desk() {
        let g = golden();
        let home = g["home"].as_str().unwrap();
        let root = std::env::temp_dir().join(format!("ls-toolbox-rc-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let case = g["cases"].as_array().unwrap().iter().find(|c| c["name"] == "switches").unwrap();
        let env = env_of(case, home, &root);
        assert_eq!(env.cfg["sandboxCode"], json!(true));
        // Node's toolbox is untouched: the sandbox group with run_in_sandbox.
        let node = Groups::start(&env, "", Some("qwen3"), &[]).unwrap();
        assert!(node.ids().iter().any(|id| node.tools_of(id).unwrap().iter().any(|t| t == "run_in_sandbox")));
        // Lightsmith's: run_code right after the core tools, the contract's words untidied, and no run_in_sandbox.
        let gs = node.with_run_code(&env);
        let list = gs.front_desk_tools(&env).unwrap();
        let names: Vec<&str> = list.iter().map(|s| s["function"]["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"run_code"));
        assert!(!names.contains(&"run_in_sandbox"));
        assert!(!gs.toolbox_prompt().contains("sandbox ="));
        let rc = list.iter().find(|s| s["function"]["name"] == "run_code").unwrap();
        assert_eq!(rc, run_code_schema());
        assert!(rc["function"]["parameters"]["properties"]["tests"]["description"].as_str().unwrap().starts_with("Optional."));
        // Off: nothing changes.
        let mut off_env = env.clone();
        off_env.cfg["sandboxCode"] = json!(false);
        let plain = Groups::start(&off_env, "", Some("qwen3"), &[]).unwrap();
        let before: Vec<Value> = plain.front_desk_tools(&off_env).unwrap();
        assert_eq!(plain.with_run_code(&off_env).front_desk_tools(&off_env).unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn use_tools_says_its_chip() {
        assert_eq!(use_tools_summary(Some(&json!(" Pictures "))), "Using his picture, video and music tools");
        assert_eq!(use_tools_summary(Some(&json!("data"))), "Using more of his tools");
        assert_eq!(use_tools_summary(None), "Using more of his tools");
    }
}

/// One walk, start to end, for models that take the first page for all there is. Every name is made up, so none of it can
/// be taken for a fact.
const EXAMPLE: &str = " Example: \"Where was the builder of Velmar Bridge born?\" 1. action search, query \"Velmar Bridge builder\". 2. action open on the path it gives: the builder is Ansa Torrel. 3. action open, path \"Ansa Torrel\", for the birthplace. Answer once a page says it.";

/// Lightsmith's lookup tool (knowledge.rs), last in the list so the tools before it stay as Bob sends them. Offered
/// only with "knowledgeLookup" on and something to search: an installed plugin's facts or a knowledge library pack
/// (library.rs), and, once one of those is there or the switch is set on by hand, Topics and older chat too. On by
/// default (8 Dec 2026), but a home with no facts and no packs gets no tool, so its requests stay Bob's. Worked out
/// once per run with the rest of the list.
pub fn lookup_tool(env: &Env) -> Option<Value> {
    // A plugin's own facts (TACCO's ships) are looked up whenever the plugin is installed: the quiz showed the gain
    // (6/100 alone, 99/100 with lookup, Dec 8). The switch adds the library, Topics and older chat.
    let all = crate::knowledge::tool_on(&env.cfg);
    let shelf = crate::knowledge::shelf(&crate::knowledge::plugins_dir(&env.home));
    let past = if all { crate::knowledge::past_shelf(&env.home.data_dir) } else { std::sync::Arc::new(crate::knowledge::Shelf::default()) };
    let packs = if all { crate::library::names_on(&crate::library::dir(&env.home), &env.cfg) } else { Vec::new() };
    // On by default, but a home with no facts and no packs gets no tool (its requests stay Bob's) unless the switch
    // was set on by hand.
    let set_on = env.cfg.get(crate::knowledge::SWITCH) == Some(&Value::Bool(true));
    if shelf.facts.is_empty() && packs.is_empty() && (!set_on || past.facts.is_empty()) {
        return None;
    }
    let names: Vec<&str> = shelf.plugins.iter().map(|p| p.1.as_str()).collect();
    let mut parts: Vec<String> = Vec::new();
    if !packs.is_empty() {
        parts.push(format!("reference knowledge (packs: {})", packs.join(", ")));
    }
    if !names.is_empty() {
        parts.push(format!("facts installed with these plugins ({})", names.join(", ")));
    }
    if all {
        parts.push("what was said in earlier chats and Topics that are no longer in view".into());
    }
    let mut args = json!({ "query": { "type": "string", "description": "What to look up, in a few key words (names, numbers)" } });
    let mut required = json!(["query"]);
    let (mut walk, mut example) = ("", "");
    if !packs.is_empty() || (all && !shelf.facts.is_empty() && crate::library::dir(&env.home).is_dir()) {
        args["action"] = json!({ "type": "string", "enum": crate::lightwell_browse::ACTIONS, "description": "Leave out to look up query. map: all packs. browse: the branches and items at path. search: items matching query, inside path if given. open: everything on the item at path. related: its neighbours and links, or with query the links of that kind" });
        args["path"] = json!({ "type": "string", "description": "A subject, a branch or an item as a reply writes it (Pack > Branch > Item), or an item's name" });
        args["offset"] = json!({ "type": "integer", "description": "For the next page, the number the last page gave" });
        required = json!([]);
        walk = " The library can also be gone through like folders, with action.";
        // Left out only to measure what it does (docs/lookup-trial.md, `--settings`).
        if env.cfg.get("lookupExample") != Some(&Value::Bool(false)) {
            example = EXAMPLE;
        }
    }
    Some(tidy_schema(&json!({
        "type": "function",
        "function": {
            "name": "lookup",
            "description": format!("Look up {}. Use it before answering about those subjects{}.{walk}{example} Say which game patch a fact is for. If it finds nothing, {}.", parts.join(", and "), if all { " or about past decisions" } else { "" }, if super::run_tools::web_on(&env.cfg) { "look it up with web_search" } else { "say you don't know" }),
            "parameters": { "type": "object", "properties": args, "required": required }
        }
    })))
}
