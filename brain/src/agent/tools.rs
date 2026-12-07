// The tool list a step offers (brain-prompting.js frontDeskTools and toolSchemas, toolbox.js, tool-sets.js) and the
// "More you CAN do" line that goes with it. Only the tools a default home offers are here (tools.json, Bob's own
// wording with {{USER}} and {{HOME}} left in); a turn whose words add a tool group is refused (Unsupported), since the
// group's tools aren't ported yet.

use super::{unsupported, who, words, Built, Env, Os};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;

/// The core tools, in the order Node offers them (toolbox.js CORE).
const CORE: &[&str] = &["notice_board", "remember", "reminders", "list_folder", "read_file", "web_search", "fetch_page", "bob_help", "ask_specialist", "show_made", "pick_session", "edit_my_message", "offer_setup", "use_tools", "ask_user"];
/// Tools a default home switches off (brain-prompting.js offTools with every setting at its default).
const OFF: &[&str] = &["web_search", "fetch_page", "pick_session", "edit_my_message"];

/// Bob's tool schemas, tidied, with {{USER}} and {{HOME}} still in (taken from his source and his requests).
fn schemas() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(include_str!("tools.json")).expect("tools.json is valid JSON"))
}

/// A tool's schema as tools.json keeps it ({{USER}} and {{HOME}} still in), for checking what goes into a call.
pub fn raw_schema(name: &str) -> Option<&'static Value> {
    schema(name)
}

fn schema(name: &str) -> Option<&'static Value> {
    schemas().get(name)
}

/// A brain family's tool set (tool-sets.js): every Qwen family uses Bob's wording less two helpers.
pub fn family_hides(family: Option<&str>) -> Built<&'static [&'static str]> {
    match family {
        Some("qwen3" | "qwen3.5" | "qwen3-coder" | "qwen2.5") => Ok(&["ask_specialist", "pick_session"]),
        Some(f) => unsupported(format!("the tool wording for the {f} brain family")),
        None => unsupported("the tool wording for a brain of no known family"),
    }
}

/// One toolbox group a default home has: its id, what use_tools says about it, and the words that add it to a turn.
struct Group {
    id: &'static str,
    what: String,
    words: &'static Regex,
}

fn rx(cell: &'static OnceLock<Regex>, src: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(src).expect("a group's words compile"))
}

/// toolbox.js groupsFor on a default home: pictures (the makers that aren't set up say so), diagrams, documents,
/// memory and calc, in that order.
fn groups_for(env: &Env) -> Built<Vec<Group>> {
    static P: OnceLock<Regex> = OnceLock::new();
    static D: OnceLock<Regex> = OnceLock::new();
    static O: OnceLock<Regex> = OnceLock::new();
    static M: OnceLock<Regex> = OnceLock::new();
    static C: OnceLock<Regex> = OnceLock::new();
    if env.can.workshop {
        return unsupported("the Advanced workshop's tools (ComfyUI is set up)");
    }
    let can = env.can;
    let makers = [("make pictures", can.pictures), ("make video clips", can.video), ("make music", can.music), ("make sound effects", can.sfx)];
    let not_yet: Vec<&str> = makers.iter().filter(|m| !m.1).map(|m| m.0).collect();
    let mut ready: Vec<&str> = makers.iter().filter(|m| m.1).map(|m| m.0).collect();
    // PICTURE_WHAT in the group's tool order: make_image, make_video, save_reference, make_music, make_sound, save_as.
    let order = ["make pictures", "make video clips", "save reference pictures", "make music", "make sound effects", "save what you made as another file type (mp3, jpg...)"];
    ready.push("save reference pictures");
    ready.push("save what you made as another file type (mp3, jpg...)");
    ready.sort_by_key(|r| order.iter().position(|o| o == r));
    let mut not_yet_sorted = not_yet.clone();
    not_yet_sorted.sort_by_key(|r| order.iter().position(|o| o == r));
    let pictures = [
        if not_yet_sorted.is_empty() { String::new() } else { format!("{} (not set up yet: calling {} offers to set it up)", not_yet_sorted.join(", "), if not_yet_sorted.len() > 1 { "one" } else { "it" }) },
        ready.join(", "),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ");
    Ok(vec![
        Group { id: "pictures", what: pictures, words: rx(&P, words::WORDS_PICTURES) },
        Group { id: "diagrams", what: words::WHAT_DIAGRAMS.into(), words: rx(&D, words::WORDS_DIAGRAMS) },
        Group { id: "documents", what: words::WHAT_DOCUMENTS.into(), words: rx(&O, words::WORDS_DOCUMENTS) },
        Group { id: "memory", what: words::WHAT_MEMORY.into(), words: rx(&M, words::WORDS_MEMORY) },
        Group { id: "calc", what: words::WHAT_CALC.into(), words: rx(&C, words::WORDS_CALC) },
    ])
}

/// The tool groups of one turn: the ones a default home has, which of them are added (the user's words, "I can't"
/// and the end-of-turn checks add them; use_tools does in Node), and what the answering brain's family hides.
#[derive(Clone)]
pub struct Groups {
    all: Vec<(String, String)>,
    hide: &'static [&'static str],
    /// The groups added so far, in the order they were added (Node's Set).
    pub loaded: Vec<String>,
    /// Instant file search is on (Lightsmith's own `fileSearch`): find_files joins the core tools, after list_folder.
    find: bool,
}

/// toolbox.js and more-tools.js: each default group's tools that a default home can use, in Node's order.
fn group_tools(id: &str) -> &'static [&'static str] {
    match id {
        "pictures" => &["make_image", "make_video", "save_reference", "make_music", "make_sound", "save_as"],
        "diagrams" => &["make_diagram"],
        "documents" => &["write_file", "edit_file", "save_spreadsheet", "search_files", "code_map", "git_look"],
        "memory" => &["forget_topic", "tool_record"],
        "calc" => &["calculate"],
        _ => &[],
    }
}

/// The tools that ask for an OK on a card of their own (a `check`): with one of them offered, ask_together comes too.
const CHECKED: &[&str] = &["write_file", "edit_file", "save_spreadsheet", "forget_topic"];

impl Groups {
    /// brain-prompting.js startGroups for a turn: the groups the user's words point at (toolbox.js guessGroups). The
    /// groups the Memory model matched by meaning, and those a chat used lately (stickyGroups), aren't ported.
    /// brain-prompting.js startGroups: the groups the message's words add, then the groups this chat used in its last
    /// few messages (`sticky`, brain.stickyGroups).
    pub fn start(env: &Env, text: &str, family: Option<&str>, sticky: &[String]) -> Built<Groups> {
        let all = groups_for(env)?;
        if let Some(g) = env.meaning_groups.first() {
            return unsupported(format!("the {g} tool group, which the Memory model matched by meaning"));
        }
        let loaded: Vec<String> = all.iter().filter(|g| g.words.is_match(text)).map(|g| g.id.to_string()).collect();
        let find = super::is_true(&env.cfg, "/fileSearch");
        let mut g = Groups { all: all.into_iter().map(|g| (g.id.to_string(), g.what)).collect(), hide: family_hides(family)?, loaded, find };
        for id in sticky {
            if !g.loaded.contains(id) {
                g.loaded.push(id.clone());
            }
        }
        Ok(g)
    }
    /// The groups a default home has, in Node's order.
    pub fn ids(&self) -> Vec<String> {
        self.all.iter().map(|g| g.0.clone()).collect()
    }
    /// Adds a group to this turn (ctx.loaded.add); a group this home doesn't have is left out, as Node's groupsFor check.
    pub fn add(&mut self, id: &str) {
        if self.all.iter().any(|g| g.0 == id) && !self.loaded.iter().any(|g| g == id) {
            self.loaded.push(id.to_string());
        }
    }
    /// The groups not added yet.
    pub fn missing(&self) -> Vec<String> {
        self.all.iter().filter(|g| !self.loaded.contains(&g.0)).map(|g| g.0.clone()).collect()
    }
    /// The group a tool belongs to (toolbox.js groupOf), if any.
    pub fn group_of(&self, tool: &str) -> Option<String> {
        self.all.iter().find(|g| group_tools(&g.0).contains(&tool)).map(|g| g.0.clone())
    }
    pub fn has(&self, id: &str) -> bool {
        self.loaded.iter().any(|g| g == id)
    }
    pub fn hides(&self, tool: &str) -> bool {
        self.hide.contains(&tool)
    }
    /// brain-prompting.js usable for a default home: a tool Bob has that isn't switched off.
    pub fn usable(&self, tool: &str) -> bool {
        (CORE.contains(&tool) || self.all.iter().any(|g| group_tools(&g.0).contains(&tool)) || (tool == "find_files" && self.find)) && !OFF.contains(&tool)
    }
    /// toolbox.js toolboxPrompt: the groups not added yet, one line.
    pub fn toolbox_prompt(&self) -> String {
        let open: Vec<String> = self.all.iter().filter(|g| !self.loaded.contains(&g.0)).map(|(id, what)| format!("{id} = {what}")).collect();
        if open.is_empty() {
            return String::new();
        }
        format!("\n\nMore you CAN do: call use_tools with a group, then its tool. {}. Never say you can't do these.", open.join("; "))
    }
    /// frontDeskTools: the core (less what is off or hidden), then use_tools naming the groups not added yet.
    pub fn front_desk_tools(&self, env: &Env) -> Built<Vec<Value>> {
        let mut names: Vec<&str> = CORE.to_vec();
        if self.find {
            let at = names.iter().position(|n| *n == "list_folder").map_or(names.len(), |i| i + 1);
            names.insert(at, "find_files");
        }
        for g in &self.loaded {
            for t in group_tools(g) {
                if !names.contains(t) {
                    names.push(t);
                }
            }
        }
        if names.iter().any(|n| CHECKED.contains(n) && self.usable(n)) {
            names.push("ask_together");
        }
        let names: Vec<&str> = names.into_iter().filter(|n| *n != "use_tools" && (self.usable(n) || *n == "ask_together") && !self.hides(n)).collect();
        let mut list = tool_schemas(env, &names)?;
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
        Ok(list)
    }
}

/// brain-prompting.js toolSchemas: each tool's schema with the user's name and the home folder filled in, tidied.
pub fn tool_schemas(env: &Env, names: &[&str]) -> Built<Vec<Value>> {
    let who = who(&env.cfg);
    // Node fills the name into the JSON text as it is: a quote or backslash in it would break the schema there.
    if who.contains(['"', '\\']) || who.chars().any(|c| c < ' ') {
        return unsupported("a user name with a quote, backslash or control character in it");
    }
    let home = serde_json::to_string(&env.home_dir).expect("a string serializes");
    let home = &home[1..home.len() - 1];
    names
        .iter()
        .map(|n| {
            let Some(s) = schema(n) else { return unsupported(format!("the {n} tool's schema")) };
            let text = serde_json::to_string(s).expect("a schema serializes").replace("{{USER}}", &who).replace("{{HOME}}", home);
            Ok(tidy_schema(&serde_json::from_str(&text).expect("a filled schema is still JSON")))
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

/// solo-effort.js lookOnly for the tools this slice offers (none of them asks for an OK).
pub fn look_only(name: &str) -> bool {
    const CHANGES: &[&str] = &["write", "edit", "save", "post", "add", "delete", "remove", "move", "copy", "rename", "make", "run", "send", "set", "schedule", "create", "update", "apply", "install", "sort", "convert", "pin", "forget", "remember", "take", "offer", "hire", "pick", "show", "ask", "discord", "spending", "work", "drive", "click", "type", "press"];
    const BOTH: &[&str] = &["notice_board", "reminders", "pass_note", "watch_page", "pack_job", "meeting_notes", "workshop_run"];
    !name.is_empty() && !BOTH.contains(&name) && !name.split('_').any(|w| CHANGES.contains(&w))
}

/// The reviewer copy's tools (brain-hats.js wearHat): it reads, never changes. Web tools only with Web search on.
pub fn reviewer_tools(env: &Env) -> Built<Vec<Value>> {
    tool_schemas(env, &["list_folder", "read_file", "search_files"])
}

/// One setting Bob may offer to switch on (setup-offer.js switchFor).
pub struct Switch {
    pub key: String,
    pub name: String,
}

/// setup-offer.js SWITCH_KEYS through switchFor, for a home with Web search, the workshop and every Hand off
/// (check_settings refuses the rest). A Hand that is only a trial here (Open and use apps on Mac and Linux) is left out.
pub fn switches_off(env: &Env) -> Vec<Switch> {
    const HANDS: &[(&str, &str)] = &[("files", "Files"), ("sort", "Sort and rename"), ("run", "Run programs and scripts"), ("schedules", "Schedules"), ("apps", "Open and use apps"), ("office", "Office documents and converting"), ("security", "Security and privacy"), ("maker", "Make his own tools"), ("browser", "Use a browser"), ("mcp", "Connected apps (MCP)"), ("routines", "Routines"), ("packs", "Tool packs from other people")];
    let mut out = vec![Switch { key: "web".into(), name: "Web search".into() }, Switch { key: "workshop".into(), name: "Advanced workshop (ComfyUI)".into() }];
    for (id, label) in HANDS {
        if *id == "apps" && env.os != Os::Win {
            continue;
        }
        out.push(Switch { key: format!("hand:{id}"), name: format!("Let Bob use Hands, {label}") });
    }
    out
}

/// brain-setup-offers.js offerNeeded: hearing or a voice isn't set up, or a switch is off (Web search always is here).
pub fn offer_needed(env: &Env) -> bool {
    !env.can.hearing || !env.can.voice || !switches_off(env).is_empty()
}

/// Bob's Hand tools (brain.js HAND_TOOLS), for the old-results check.
pub fn hand_tool(name: &str) -> bool {
    words::HAND_TOOLS.split(' ').any(|t| t == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(cfg: Value) -> Env {
        Env { cfg, home: crate::Home::new("/none/config.json".into(), None, &json!({})), os: Os::Linux, home_dir: "/home/me".into(), ram_total: 0, ram_free: 0, can: Default::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None }
    }

    fn names(cfg: Value) -> Vec<String> {
        let e = env(cfg);
        let g = Groups::start(&e, "hello", Some("qwen3"), &[]).unwrap();
        g.front_desk_tools(&e).unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn find_files_comes_after_list_folder_only_with_instant_file_search_on() {
        let off = names(json!({}));
        assert!(!off.contains(&"find_files".to_string()));
        let on = names(json!({ "fileSearch": true }));
        let at = on.iter().position(|n| n == "list_folder").unwrap();
        assert_eq!(on[at + 1], "find_files");
        let mut rest = on.clone();
        rest.remove(at + 1);
        assert_eq!(rest, off, "nothing else changes");
        assert!(run_tools_is_look("find_files"));
    }

    fn run_tools_is_look(n: &str) -> bool {
        super::super::run_tools::is_look(n) && look_only(n)
    }
}
