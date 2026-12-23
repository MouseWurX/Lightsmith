//! The Tools page: what the assistant may work with, against the brain's `/api/hands*` routes.
//!
//! Sections: Folders (allowed and read-only), Commands (saved commands, what is running, recent commands), File jobs
//! (with Undo), Custom tools (tools the assistant made, tool packs), MCP servers, and Schedules. The switch for each
//! kind of tool stays in Settings, Tools and permissions; a section whose switch is off says so and links there.
use crate::{card, clean_path, error_words, field, field_multi, hint, lines_of, list, note_line, now_ms, num, row, tabs, text, when, Calls};
use egui::{RichText, ScrollArea, Ui};
use lightsmith_shell::{Ctx, Page, Reply, Slot};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, heading, strong, switch, Kind, Status};
use crate::pill;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const PAGE: &str = "tools";

/// The page's sections, in tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section { Folders, Commands, FileJobs, CustomTools, Mcp, Schedules }

impl Section {
    pub const ALL: [Section; 6] = [Section::Folders, Section::Commands, Section::FileJobs, Section::CustomTools, Section::Mcp, Section::Schedules];
    pub fn title(self) -> &'static str {
        match self {
            Section::Folders => "Folders",
            Section::Commands => "Commands",
            Section::FileJobs => "File jobs",
            Section::CustomTools => "Custom tools",
            Section::Mcp => "MCP servers",
            Section::Schedules => "Schedules",
        }
    }
    /// The tool switch (a Hand id in the brain) this section depends on, with its name in Settings.
    pub fn needs(self) -> (&'static str, &'static str) {
        match self {
            Section::Folders | Section::FileJobs => ("files", "File management"),
            Section::Commands => ("run", "Commands and scripts"),
            Section::CustomTools => ("maker", "Custom tools"),
            Section::Mcp => ("mcp", "MCP servers"),
            Section::Schedules => ("schedules", "Schedules"),
        }
    }
}

/// A new saved command being typed.
#[derive(Default, Clone)]
pub struct CommandForm { pub name: String, pub program: String, pub args: String, pub folder: String }

/// A new MCP server being typed: a program to start, or an address to reach.
#[derive(Default, Clone)]
pub struct McpForm { pub name: String, pub program: String, pub args: String, pub url: String, pub preset_note: String }

pub struct ToolsPage {
    /// GET /api/hands, Null until it arrives.
    pub view: Value,
    /// GET /api/hands/schedules, Null until it arrives.
    pub sched: Value,
    pub load_error: Option<String>,
    pub section: Section,
    pub calls: Calls,
    pub note: Option<(Status, String)>,
    pub new_folder: String,
    pub new_read_only: String,
    pub command: CommandForm,
    pub mcp: McpForm,
    pub mcp_paste: String,
    pub pack_path: String,
    pub pack_problems: Vec<String>,
    /// Source code shown under a custom tool or a pack tool, by key ("tool:<name>", "pack:<id>:<tool>").
    pub code: HashMap<String, String>,
    /// MCP servers whose tool list is open.
    pub mcp_open: HashSet<String>,
    /// The item waiting for its second click to be removed.
    pub confirm: Option<String>,
    started: bool,
}

impl Default for ToolsPage {
    fn default() -> Self { Self::new() }
}

/// Whether one kind of tool is on: the master switch and its own.
pub fn tool_on(view: &Value, id: &str) -> bool {
    let s = &view["settings"];
    s["enabled"] == true && s[id]["on"] == true
}

/// How a recent command ended, as a dot and a word.
pub fn run_status(r: &Value) -> (Status, String) {
    if !text(r, "why").is_empty() {
        return (Status::Bad, "Did not start".into());
    }
    match text(r, "killed") {
        "stopped" => return (Status::Warn, "Stopped".into()),
        "timeout" => return (Status::Warn, "Timed out".into()),
        "" => {}
        other => return (Status::Warn, crate::graph::sentence(other)),
    }
    match r.get("code").and_then(Value::as_i64) {
        Some(0) => (Status::Ok, "Finished".into()),
        Some(c) => (Status::Bad, format!("Exit code {c}")),
        None => (Status::Off, "Unknown".into()),
    }
}

/// A custom tool's or a pack's state, when it is not plain on or off.
pub fn state_words(state: &str) -> Option<(Status, &'static str)> {
    match state {
        "changed" => Some((Status::Bad, "Changed on disk")),
        "missing" => Some((Status::Bad, "Files missing")),
        "on" => Some((Status::Ok, "On")),
        "off" => Some((Status::Off, "Off")),
        _ => None,
    }
}

/// An MCP server's status: running, reachable with N tools, failed, or not checked yet.
pub fn mcp_status(s: &Value) -> (Status, String) {
    if s["running"] == true {
        return (Status::Busy, "Running".into());
    }
    let problem = if text(s, "problem").is_empty() { text(s, "error") } else { text(s, "problem") };
    if !problem.is_empty() {
        return (Status::Bad, "Failed".into());
    }
    if num(s.get("checked")) > 0 {
        let n = list(s, "tools").len();
        return (Status::Ok, format!("{n} tool{}", if n == 1 { "" } else { "s" }));
    }
    (Status::Off, "Not checked".into())
}

/// The words for what Undo did, from `/api/hands/undo`'s answer.
pub fn undo_words(r: &Value) -> String {
    let manual = list(r, "manual").len();
    let failed: Vec<&str> = list(r, "failed").iter().filter_map(Value::as_str).collect();
    let mut s = "File job undone.".to_string();
    if manual > 0 {
        s += &format!(" {manual} item{} went to the Recycle Bin; restore {} from there.", if manual == 1 { "" } else { "s" }, if manual == 1 { "it" } else { "them" });
    }
    if !failed.is_empty() {
        s += &format!(" Could not undo: {}.", failed.join("; "));
    }
    s
}

/// The command line of a saved command.
pub fn command_line(r: &Value) -> String {
    let mut parts = vec![text(r, "cmd").to_string()];
    parts.extend(list(r, "args").iter().filter_map(Value::as_str).map(String::from));
    parts.join(" ")
}

impl ToolsPage {
    pub fn new() -> Self {
        ToolsPage {
            view: Value::Null,
            sched: Value::Null,
            load_error: None,
            section: Section::Folders,
            calls: Calls::default(),
            note: None,
            new_folder: String::new(),
            new_read_only: String::new(),
            command: CommandForm::default(),
            mcp: McpForm::default(),
            mcp_paste: String::new(),
            pack_path: String::new(),
            pack_problems: Vec::new(),
            code: HashMap::new(),
            mcp_open: HashSet::new(),
            confirm: None,
            started: false,
        }
    }

    pub fn in_flight(&self) -> usize { self.calls.len() }

    /// Reads the tools view and the schedules again.
    pub fn load(&mut self, cx: &Ctx) {
        self.calls.get(cx, PAGE, "load", "/api/hands");
        self.calls.get(cx, PAGE, "sched", "/api/hands/schedules");
    }

    fn act(&mut self, cx: &Ctx, tag: &str, path: &str, body: Value) {
        self.note = None;
        self.calls.post(cx, PAGE, &format!("act:{tag}"), path, body);
    }

    fn settings(&self) -> &Value { &self.view["settings"] }

    fn strings(&self, k: &str) -> Vec<String> {
        list(self.settings(), k).iter().filter_map(Value::as_str).map(String::from).collect()
    }

    // ---- Actions (public so tests press them without drawing) ----

    pub fn add_folder(&mut self, cx: &Ctx) {
        let f = clean_path(&self.new_folder);
        if f.is_empty() {
            return;
        }
        let mut folders = self.strings("folders");
        if folders.contains(&f) {
            self.note = Some((Status::Warn, "That folder is already allowed.".into()));
            return;
        }
        folders.push(f);
        self.act(cx, "folders", "/api/hands/settings", json!({ "folders": folders }));
    }

    pub fn remove_folder(&mut self, cx: &Ctx, f: &str) {
        let folders: Vec<String> = self.strings("folders").into_iter().filter(|x| x != f).collect();
        self.act(cx, "folders", "/api/hands/settings", json!({ "folders": folders }));
    }

    pub fn allow_candidate(&mut self, cx: &Ctx, f: &str) {
        let mut folders = self.strings("folders");
        if !folders.iter().any(|x| x == f) {
            folders.push(f.to_string());
        }
        self.act(cx, "folders", "/api/hands/settings", json!({ "folders": folders }));
    }

    pub fn add_read_only(&mut self, cx: &Ctx) {
        let f = clean_path(&self.new_read_only);
        if f.is_empty() {
            return;
        }
        let mut ro = self.strings("readOnlyFolders");
        if ro.contains(&f) {
            self.note = Some((Status::Warn, "That folder is already read-only.".into()));
            return;
        }
        ro.push(f);
        self.act(cx, "readonly", "/api/hands/settings", json!({ "readOnlyFolders": ro }));
    }

    pub fn remove_read_only(&mut self, cx: &Ctx, f: &str) {
        let ro: Vec<String> = self.strings("readOnlyFolders").into_iter().filter(|x| x != f).collect();
        self.act(cx, "readonly", "/api/hands/settings", json!({ "readOnlyFolders": ro }));
    }

    pub fn save_command(&mut self, cx: &Ctx) {
        let c = self.command.clone();
        if c.name.trim().is_empty() || c.program.trim().is_empty() {
            self.note = Some((Status::Warn, "Enter a name and a program.".into()));
            return;
        }
        self.act(cx, "recipe-save", "/api/hands/recipes", json!({ "save": { "name": c.name.trim(), "cmd": c.program.trim(), "args": lines_of(&c.args), "cwd": clean_path(&c.folder) } }));
    }

    pub fn remove_command(&mut self, cx: &Ctx, name: &str) { self.act(cx, "recipe-remove", "/api/hands/recipes", json!({ "remove": name })); }
    pub fn run_command(&mut self, cx: &Ctx, name: &str) { self.act(cx, &format!("run:{name}"), "/api/hands/run-recipe", json!({ "name": name })); }
    pub fn stop_run(&mut self, cx: &Ctx, id: &str) { self.act(cx, &format!("stop:{id}"), "/api/hands/stop", json!({ "runId": id })); }
    pub fn undo(&mut self, cx: &Ctx, id: &str) { self.act(cx, &format!("undo:{id}"), "/api/hands/undo", json!({ "id": id })); }
    pub fn stop_all(&mut self, cx: &Ctx) { self.act(cx, "stop-all", "/api/hands/stop-all", json!({})); }
    pub fn resume(&mut self, cx: &Ctx) { self.act(cx, "resume", "/api/hands/hold", json!({ "held": false })); }

    pub fn set_tool(&mut self, cx: &Ctx, name: &str, on: bool) { self.act(cx, &format!("tool:{name}"), "/api/hands/mytools", json!({ "name": name, "on": on })); }
    pub fn remove_tool(&mut self, cx: &Ctx, name: &str) { self.act(cx, &format!("tool-remove:{name}"), "/api/hands/mytools", json!({ "name": name, "remove": true })); }
    pub fn toggle_tool_code(&mut self, cx: &Ctx, name: &str) {
        let key = format!("tool:{name}");
        if self.code.remove(&key).is_none() {
            self.calls.post(cx, PAGE, &format!("code:{key}"), "/api/hands/mytools", json!({ "name": name, "code": true }));
        }
    }
    pub fn check_sandbox(&mut self, cx: &Ctx) { self.act(cx, "sandbox", "/api/hands/sandbox", json!({})); }

    pub fn set_pack(&mut self, cx: &Ctx, id: &str, on: bool) { self.act(cx, &format!("pack:{id}"), "/api/hands/packs", json!({ "id": id, "on": on })); }
    pub fn remove_pack(&mut self, cx: &Ctx, id: &str) { self.act(cx, &format!("pack-remove:{id}"), "/api/hands/packs", json!({ "id": id, "remove": true })); }
    pub fn add_pack(&mut self, cx: &Ctx) {
        let p = clean_path(&self.pack_path);
        if p.is_empty() {
            self.note = Some((Status::Warn, "Enter the full path of the pack's folder or .zip file.".into()));
            return;
        }
        self.pack_problems.clear();
        self.act(cx, "pack-add", "/api/hands/packs", json!({ "add": p }));
    }
    pub fn toggle_pack_code(&mut self, cx: &Ctx, id: &str, tool: &str) {
        let key = format!("pack:{id}:{tool}");
        if self.code.remove(&key).is_none() {
            self.calls.post(cx, PAGE, &format!("code:{key}"), "/api/hands/packs", json!({ "id": id, "tool": tool, "code": true }));
        }
    }

    pub fn set_mcp(&mut self, cx: &Ctx, id: &str, on: bool) { self.act(cx, &format!("mcp:{id}"), "/api/hands/mcp", json!({ "id": id, "on": on })); }
    pub fn check_mcp(&mut self, cx: &Ctx, id: &str) { self.act(cx, &format!("mcp-check:{id}"), "/api/hands/mcp", json!({ "id": id, "check": true })); }
    pub fn remove_mcp(&mut self, cx: &Ctx, id: &str) { self.act(cx, &format!("mcp-remove:{id}"), "/api/hands/mcp", json!({ "id": id, "remove": true })); }
    pub fn install_blender(&mut self, cx: &Ctx) { self.act(cx, "blender-link", "/api/hands/mcp", json!({ "blenderLink": true })); }
    pub fn set_way3d(&mut self, cx: &Ctx, way: &str) { self.act(cx, "way3d", "/api/hands/mcp", json!({ "way3d": way })); }
    pub fn use_preset(&mut self, id: &str) {
        let p = &self.view["mcp"]["presets"][id];
        if p.is_null() {
            return;
        }
        self.mcp = McpForm {
            name: text(p, "name").into(),
            program: text(p, "cmd").into(),
            args: list(p, "args").iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
            url: text(p, "url").into(),
            preset_note: text(p, "note").into(),
        };
    }
    pub fn add_mcp(&mut self, cx: &Ctx) {
        let f = self.mcp.clone();
        let (program, url) = (f.program.trim(), f.url.trim());
        if f.name.trim().is_empty() || (program.is_empty() && url.is_empty()) {
            self.note = Some((Status::Warn, "Enter a name, and a program or an address.".into()));
            return;
        }
        if !program.is_empty() && !url.is_empty() {
            self.note = Some((Status::Warn, "Enter a program or an address, not both.".into()));
            return;
        }
        self.act(cx, "mcp-add", "/api/hands/mcp", json!({ "add": { "name": f.name.trim(), "cmd": program, "args": lines_of(&f.args), "url": url } }));
    }
    pub fn import_mcp(&mut self, cx: &Ctx) {
        if self.mcp_paste.trim().is_empty() {
            return;
        }
        let p = self.mcp_paste.clone();
        self.act(cx, "mcp-paste", "/api/hands/mcp", json!({ "paste": p }));
    }

    pub fn set_schedule(&mut self, cx: &Ctx, id: &str, on: bool) { self.act(cx, &format!("sched:{id}"), "/api/hands/schedules", json!({ "id": id, "on": on })); }
    pub fn remove_schedule(&mut self, cx: &Ctx, id: &str) { self.act(cx, &format!("sched-remove:{id}"), "/api/hands/schedules", json!({ "remove": id })); }
    pub fn set_wake_task(&mut self, cx: &Ctx, on: bool) { self.act(cx, "sched-task", "/api/hands/schedules", json!({ "windowsTask": on })); }

    /// Removes on the second click: the first one arms it and returns false.
    fn second_click(&mut self, key: &str) -> bool {
        if self.confirm.as_deref() == Some(key) {
            self.confirm = None;
            true
        } else {
            self.confirm = Some(key.to_string());
            false
        }
    }

    // ---- Replies ----

    pub fn reply(&mut self, tag: &str, r: Result<Value, String>, cx: &Ctx) {
        self.calls.done(tag);
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                if tag == "load" {
                    self.load_error = Some(error_words(&e));
                } else if tag != "sched" {
                    self.note = Some((Status::Bad, error_words(&e)));
                }
                if tag == "act:pack-add" {
                    self.load(cx);
                }
                return;
            }
        };
        if tag == "load" {
            self.load_error = None;
            self.view = v;
            return;
        }
        if tag == "sched" {
            self.sched = v;
            return;
        }
        if let Some(key) = tag.strip_prefix("code:") {
            self.code.insert(key.to_string(), text(&v, "code").to_string());
            return;
        }
        let Some(act) = tag.strip_prefix("act:") else { return };
        // Every action but Stop, Run and the schedules answers with the whole tools view.
        if v.get("settings").is_some() {
            let mut fresh = v.clone();
            if let Some(o) = fresh.as_object_mut() {
                for k in ["note", "refused", "done", "failed", "manual", "problems", "stopped"] {
                    o.remove(k);
                }
            }
            self.view = fresh;
        }
        let note = text(&v, "note").to_string();
        let ok = |s: &str| Some((Status::Ok, s.to_string()));
        self.note = match act.split(':').next().unwrap_or("") {
            "folders" | "readonly" => {
                let refused: Vec<&str> = list(&v, "refused").iter().filter_map(Value::as_str).collect();
                if refused.is_empty() {
                    if act == "folders" { self.new_folder.clear() } else { self.new_read_only.clear() }
                    ok("Folders saved.")
                } else {
                    Some((Status::Bad, format!("Not a folder on this computer: {}. Check the path and try again.", refused.join(", "))))
                }
            }
            "recipe-save" => {
                self.command = CommandForm::default();
                self.load(cx);
                ok("Command saved.")
            }
            "recipe-remove" => {
                self.load(cx);
                ok("Command removed.")
            }
            "run" => ok("Command started. Its output appears in Chat."),
            "stop" => {
                self.load(cx);
                ok("Stop sent.")
            }
            "undo" => Some((if list(&v, "failed").is_empty() { Status::Ok } else { Status::Warn }, undo_words(&v))),
            "stop-all" => {
                let n = num(v.get("stopped"));
                ok(&format!("Stopped {n} task{}. All tools are off; turn them back on in Settings, Tools and permissions.", if n == 1 { "" } else { "s" }))
            }
            "resume" => ok("Tools resumed."),
            "tool" => ok("Custom tool updated."),
            "tool-remove" => ok("Custom tool removed. It stays in Recently deleted for 30 days."),
            "sandbox" => match &self.view["selfTools"]["sandbox"] {
                s if s["ok"] == true => ok("The sandbox holds."),
                s => Some((Status::Bad, format!("The sandbox did not hold: {}.", if text(s, "why").is_empty() { "reason unknown" } else { text(s, "why") }))),
            },
            "pack-add" if !list(&v, "problems").is_empty() => {
                self.pack_problems = list(&v, "problems").iter().filter_map(Value::as_str).map(String::from).collect();
                Some((Status::Bad, "That pack can't be added. The reasons are listed under Tool packs.".into()))
            }
            "pack-add" => {
                self.pack_path.clear();
                ok(if note.is_empty() { "Tool pack added, switched off. Review its tools, then switch it on." } else { &note })
            }
            "mcp-add" | "mcp-paste" => {
                self.mcp = McpForm::default();
                self.mcp_paste.clear();
                ok("MCP server added, switched off. Press Check, then switch it on.")
            }
            "mcp-check" => {
                let id = act.split_once(':').map(|x| x.1).unwrap_or("");
                let s = list(&self.view["mcp"], "servers").iter().find(|s| text(s, "id") == id).cloned().unwrap_or(Value::Null);
                match mcp_status(&s) {
                    (Status::Bad, _) => Some((Status::Bad, format!("Could not reach {}: {}", text(&s, "name"), if text(&s, "problem").is_empty() { text(&s, "error") } else { text(&s, "problem") }))),
                    (_, w) => ok(&format!("Reached {}: {w}.", text(&s, "name"))),
                }
            }
            "mcp" | "pack" => ok("Saved."),
            "mcp-remove" | "pack-remove" => ok("Removed."),
            "sched" | "sched-remove" | "sched-task" => {
                if v.get("list").is_some() {
                    self.sched = v.clone();
                }
                ok(match act.split(':').next() {
                    Some("sched-remove") => "Schedule removed.",
                    Some("sched-task") => "Saved.",
                    _ => "Schedule saved.",
                })
            }
            _ => None,
        };
    }

    // ---- Drawing ----

    fn header(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(strong("Tools", TITLE).color(t.text));
            ui.add_space(SPACE[2]);
            if !self.view.is_null() {
                let s = self.settings();
                if s["enabled"] != true {
                    badge(ui, Status::Off, "Off");
                } else if s["held"] == true {
                    badge(ui, Status::Warn, "Stopped");
                } else {
                    badge(ui, Status::Ok, "On");
                    if s["free"] == true {
                        badge(ui, Status::Warn, "Autonomy on");
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, Kind::Secondary, Some("settings"), "Tools and permissions").clicked() {
                    cx.go_to = Some("settings");
                }
                if button(ui, Kind::Ghost, None, "Refresh").clicked() {
                    self.load(cx);
                }
                let s = self.settings().clone();
                if s["enabled"] == true && s["held"] == true {
                    if button(ui, Kind::Primary, None, "Resume").clicked() {
                        self.resume(cx);
                    }
                } else if s["enabled"] == true && button(ui, Kind::Danger, None, "Stop all").on_hover_text("Stops every running command and app, declines waiting approvals and turns all tools off.").clicked() {
                    self.stop_all(cx);
                }
            });
        });
        ui.label(RichText::new("Folders, saved commands, custom tools and MCP servers the assistant can use.").size(SMALL).color(t.muted));
        ui.add_space(SPACE[2]);
    }

    fn needs_line(&self, ui: &mut Ui, section: Section) {
        let (id, name) = section.needs();
        if !tool_on(&self.view, id) {
            let t = lightsmith_ui::theme_of(ui.ctx());
            ui.horizontal_wrapped(|ui| {
                badge(ui, Status::Off, "Off");
                ui.label(RichText::new(format!("{name} is off, so the assistant does not use these. Turn it on in Settings, Tools and permissions.")).size(SMALL).color(t.muted));
            });
            ui.add_space(SPACE[1]);
        }
    }

    fn folders(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        heading(ui, "Allowed folders");
        let folders = self.strings("folders");
        let candidates: Vec<String> = list(&self.view, "candidates").iter().filter_map(Value::as_str).filter(|c| !folders.iter().any(|f| f == c)).map(String::from).collect();
        card(ui, |ui| {
            if folders.is_empty() {
                hint(ui, "No folders yet. File tools work only inside folders on this list.");
            }
            for f in &folders {
                let key = format!("folder:{f}");
                let armed = self.confirm.as_deref() == Some(key.as_str());
                row(ui, f, &[], |ui| {
                    if button(ui, if armed { Kind::Danger } else { Kind::Ghost }, None, if armed { "Confirm remove" } else { "Remove" }).clicked() && self.second_click(&key) {
                        self.remove_folder(cx, f);
                    }
                });
            }
            for c in &candidates {
                row(ui, c, &["Suggested".to_string()], |ui| {
                    if button(ui, Kind::Secondary, None, "Allow").clicked() {
                        self.allow_candidate(cx, c);
                    }
                });
            }
            ui.add_space(SPACE[1]);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(SPACE[3] as i8, SPACE[1] as i8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_folder).hint_text("Folder path").desired_width(ui.available_width() - 90.0));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if button(ui, Kind::Secondary, None, "Add folder").clicked() || enter {
                        self.add_folder(cx);
                    }
                });
            });
        });
        heading(ui, "Read-only folders");
        let ro = self.strings("readOnlyFolders");
        card(ui, |ui| {
            hint(ui, "The assistant can read these but never change them, even inside an allowed folder.");
            for f in &ro {
                row(ui, f, &[], |ui| {
                    if button(ui, Kind::Ghost, None, "Remove").clicked() {
                        self.remove_read_only(cx, f);
                    }
                });
            }
            egui::Frame::new().inner_margin(egui::Margin::symmetric(SPACE[3] as i8, SPACE[1] as i8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_read_only).hint_text("Folder path").desired_width(ui.available_width() - 90.0));
                    if button(ui, Kind::Secondary, None, "Add folder").clicked() {
                        self.add_read_only(cx);
                    }
                });
            });
        });
    }

    fn commands(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let now = now_ms();
        let can_run = tool_on(&self.view, "run");
        let running = list(&self.view, "running").to_vec();
        if !running.is_empty() {
            heading(ui, "Running now");
            card(ui, |ui| {
                for r in &running {
                    let id = text(r, "id").to_string();
                    row(ui, text(r, "line"), &[format!("Started {}", when(now, num(r.get("started"))).to_lowercase())], |ui| {
                        if button(ui, Kind::Danger, None, "Stop").clicked() {
                            self.stop_run(cx, &id);
                        }
                        pill(ui, Status::Busy, "Running");
                    });
                }
            });
        }
        heading(ui, "Saved commands");
        let recipes = list(&self.view, "recipes").to_vec();
        card(ui, |ui| {
            if recipes.is_empty() {
                hint(ui, "No saved commands yet. Save one below, or ask the assistant to run a command and save it.");
            }
            for r in &recipes {
                let name = text(r, "name").to_string();
                let key = format!("recipe:{name}");
                let armed = self.confirm.as_deref() == Some(key.as_str());
                row(ui, &name, &[command_line(r), format!("In {}", text(r, "cwd"))], |ui| {
                    if button(ui, if armed { Kind::Danger } else { Kind::Ghost }, None, if armed { "Confirm remove" } else { "Remove" }).clicked() && self.second_click(&key) {
                        self.remove_command(cx, &name);
                    }
                    ui.add_enabled_ui(can_run, |ui| {
                        if button(ui, Kind::Secondary, None, "Run").on_disabled_hover_text("Turn on Commands and scripts in Settings first.").clicked() {
                            self.run_command(cx, &name);
                        }
                    });
                });
            }
        });
        heading(ui, "Save a command");
        card(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
                field(ui, "Name", &mut self.command.name, "Build my app");
                field(ui, "Program", &mut self.command.program, "cargo");
                field_multi(ui, "Arguments, one per line", &mut self.command.args, "build\n--release", 2);
                field(ui, "Working folder", &mut self.command.folder, "Folder path");
                ui.add_space(SPACE[1]);
                if button(ui, Kind::Primary, None, "Save command").clicked() {
                    self.save_command(cx);
                }
            });
        });
        heading(ui, "Recent commands");
        let runs = list(&self.view, "runs").to_vec();
        card(ui, |ui| {
            if runs.is_empty() {
                hint(ui, "No commands have run yet.");
            }
            for r in &runs {
                let (s, w) = run_status(r);
                let mut lines = vec![when(now, num(r.get("at")))];
                if !text(r, "why").is_empty() {
                    lines.push(text(r, "why").to_string());
                }
                row(ui, text(r, "line"), &lines, |ui| { pill(ui, s, &w); });
            }
        });
    }

    fn file_jobs(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let now = now_ms();
        heading(ui, "Recent file jobs");
        let jobs = list(&self.view, "journal").to_vec();
        card(ui, |ui| {
            if jobs.is_empty() {
                hint(ui, "No file jobs yet. Every move, copy, rename and cleanup the assistant does is listed here and can be undone.");
            }
            for j in &jobs {
                let id = text(j, "id").to_string();
                let steps = num(j.get("steps"));
                let label = if text(j, "label").is_empty() { "File job" } else { text(j, "label") };
                row(ui, label, &[format!("{}{}", when(now, num(j.get("at"))), if steps > 0 { format!(", {steps} step{}", if steps == 1 { "" } else { "s" }) } else { String::new() })], |ui| {
                    if j["undone"] == true {
                        pill(ui, Status::Off, "Undone");
                    } else if button(ui, Kind::Secondary, None, "Undo").clicked() {
                        self.undo(cx, &id);
                    }
                });
            }
        });
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.add_space(SPACE[1]);
        ui.label(RichText::new("Every action is also written to the logbook.").size(SMALL).color(t.muted));
    }

    fn custom_tools(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let now = now_ms();
        let st = self.view["selfTools"].clone();
        heading(ui, &format!("Tools the assistant made ({} of {})", list(&st, "tools").len(), num(st.get("max"))));
        card(ui, |ui| {
            if list(&st, "tools").is_empty() {
                hint(ui, "None yet. When the assistant writes a tool, it asks you before adding it here.");
            }
            for tl in list(&st, "tools") {
                let name = text(tl, "name").to_string();
                let state = text(tl, "state");
                let writes: Vec<&str> = list(tl, "writes").iter().filter_map(Value::as_str).collect();
                let lines = vec![
                    text(tl, "what").to_string(),
                    format!("Can change: {}. Internet: {}.", if writes.is_empty() { "nothing outside its folder".into() } else { writes.join("; ") }, if tl["internet"] == true { "yes" } else { "no" }),
                    match num(tl.get("lastUsed")) { 0 => "Not used yet".into(), at => format!("Last used {}", when(now, at).to_lowercase()) },
                ];
                let key = format!("tool:{name}");
                let armed = self.confirm.as_deref() == Some(key.as_str());
                let showing = self.code.contains_key(&key);
                row(ui, &name, &lines, |ui| {
                    if button(ui, if armed { Kind::Danger } else { Kind::Ghost }, None, if armed { "Confirm remove" } else { "Remove" }).clicked() && self.second_click(&key) {
                        self.remove_tool(cx, &name);
                    }
                    if button(ui, Kind::Ghost, None, if showing { "Hide code" } else { "Show code" }).clicked() {
                        self.toggle_tool_code(cx, &name);
                    }
                    if let Some((s, w)) = state_words(state).filter(|(s, _)| *s == Status::Bad) {
                        pill(ui, s, w);
                    } else {
                        let mut on = state == "on";
                        if switch(ui, &mut on).changed() {
                            self.set_tool(cx, &name, on);
                        }
                    }
                });
                if let Some(code) = self.code.get(&key) {
                    code_box(ui, code);
                }
            }
        });
        ui.add_space(SPACE[1]);
        ui.horizontal(|ui| {
            if button(ui, Kind::Secondary, None, "Check sandbox").on_hover_text("Checks that the isolated environment custom tools run in still holds.").clicked() {
                self.check_sandbox(cx);
            }
            match &st["sandbox"] {
                s if s["ok"] == true => { badge(ui, Status::Ok, "Sandbox holds"); }
                s if s.is_object() => { badge(ui, Status::Bad, "Sandbox failed"); }
                _ => {}
            }
        });

        let packs = self.view["packs"].clone();
        heading(ui, &format!("Tool packs ({} of {})", list(&packs, "packs").len(), num(packs.get("max"))));
        card(ui, |ui| {
            if list(&packs, "packs").is_empty() {
                hint(ui, "No tool packs. A pack is a folder or .zip of tools from someone else; it comes in switched off.");
            }
            for pk in list(&packs, "packs") {
                let id = text(pk, "id").to_string();
                let state = text(pk, "state");
                let by = text(pk, "by");
                let mut lines = vec![
                    [text(pk, "version"), if by.is_empty() { "" } else { by }].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", by "),
                    text(pk, "what").to_string(),
                ];
                let tools: Vec<String> = list(pk, "tools").iter().map(|t| if t.is_string() { t.as_str().unwrap_or("").to_string() } else { text(t, "name").to_string() }).filter(|s| !s.is_empty()).collect();
                if !tools.is_empty() {
                    lines.push(format!("Tools: {}", tools.join(", ")));
                }
                let key = format!("pack:{id}");
                let armed = self.confirm.as_deref() == Some(key.as_str());
                row(ui, text(pk, "name"), &lines, |ui| {
                    if button(ui, if armed { Kind::Danger } else { Kind::Ghost }, None, if armed { "Confirm remove" } else { "Remove" }).clicked() && self.second_click(&key) {
                        self.remove_pack(cx, &id);
                    }
                    if let Some((s, w)) = state_words(state).filter(|(s, _)| *s == Status::Bad) {
                        pill(ui, s, w);
                    } else {
                        let mut on = state == "on";
                        if switch(ui, &mut on).changed() {
                            self.set_pack(cx, &id, on);
                        }
                    }
                });
                if !tools.is_empty() {
                    egui::Frame::new().inner_margin(egui::Margin { left: SPACE[5] as i8, right: SPACE[3] as i8, top: 0, bottom: SPACE[1] as i8 }).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for tool in &tools {
                                let k = format!("pack:{id}:{tool}");
                                let open = self.code.contains_key(&k);
                                if button(ui, Kind::Ghost, Some("code"), &format!("{} {tool}", if open { "Hide" } else { "Show" })).clicked() {
                                    self.toggle_pack_code(cx, &id, tool);
                                }
                            }
                        });
                    });
                    for tool in &tools {
                        if let Some(code) = self.code.get(&format!("pack:{id}:{tool}")) {
                            code_box(ui, code);
                        }
                    }
                }
            }
            egui::Frame::new().inner_margin(egui::Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.pack_path).hint_text("Path of the pack's folder or .zip file").desired_width(ui.available_width() - 90.0));
                    if button(ui, Kind::Secondary, None, "Add pack").clicked() {
                        self.add_pack(cx);
                    }
                });
                let t = lightsmith_ui::theme_of(ui.ctx());
                for p in &self.pack_problems {
                    ui.label(RichText::new(p).size(SMALL).color(t.danger));
                }
            });
        });
    }

    fn mcp_servers(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let m = self.view["mcp"].clone();
        heading(ui, "MCP servers");
        card(ui, |ui| {
            if list(&m, "servers").is_empty() {
                hint(ui, "No MCP servers yet. Add one below; it comes in switched off.");
            }
            for s in list(&m, "servers") {
                let id = text(s, "id").to_string();
                let (st, w) = mcp_status(s);
                let target = if text(s, "url").is_empty() { command_line(s) } else { text(s, "url").to_string() };
                let problem = if text(s, "problem").is_empty() { text(s, "error") } else { text(s, "problem") };
                let mut lines = vec![target];
                if !problem.is_empty() {
                    lines.push(problem.chars().take(200).collect());
                }
                let key = format!("mcp:{id}");
                let armed = self.confirm.as_deref() == Some(key.as_str());
                let busy = self.calls.busy(&format!("act:mcp-check:{id}"));
                let n = list(s, "tools").len();
                let open = self.mcp_open.contains(&id);
                row(ui, text(s, "name"), &lines, |ui| {
                    let mut on = s["on"] == true;
                    if switch(ui, &mut on).changed() {
                        self.set_mcp(cx, &id, on);
                    }
                    if button(ui, if armed { Kind::Danger } else { Kind::Ghost }, None, if armed { "Confirm remove" } else { "Remove" }).clicked() && self.second_click(&key) {
                        self.remove_mcp(cx, &id);
                    }
                    if n > 0 && button(ui, Kind::Ghost, None, if open { "Hide tools" } else { "Show tools" }).clicked() {
                        if open { self.mcp_open.remove(&id); } else { self.mcp_open.insert(id.clone()); }
                    }
                    ui.add_enabled_ui(!busy, |ui| {
                        if button(ui, Kind::Secondary, None, if busy { "Checking" } else { "Check" }).clicked() {
                            self.check_mcp(cx, &id);
                        }
                    });
                    pill(ui, if busy { Status::Busy } else { st }, if busy { "Checking" } else { &w });
                });
                if open {
                    let t = lightsmith_ui::theme_of(ui.ctx());
                    egui::Frame::new().inner_margin(egui::Margin { left: SPACE[5] as i8, right: SPACE[3] as i8, top: 0, bottom: SPACE[2] as i8 }).show(ui, |ui| {
                        for tl in list(s, "tools") {
                            let mut tags = Vec::new();
                            if tl["readOnly"] == true { tags.push("read-only"); }
                            if tl["risky"] == true { tags.push("can change things"); }
                            ui.label(RichText::new(format!("{}{}: {}", text(tl, "name"), if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) }, text(tl, "what"))).size(SMALL).color(t.muted));
                        }
                    });
                }
            }
        });
        heading(ui, "3D in Blender");
        let busy = self.calls.busy("act:blender-link");
        let mesh = m["way3d"] == "mesh";
        card(ui, |ui| {
            row(ui, "Modelling method", &["Smooth blend builds from simple shapes that melt together: best for animals, faces and anything rounded. Mesh gives crisp edges and lighter files.".to_string()], |ui| {
                for (id, name, on) in [("mesh", "Mesh", mesh), ("blend", "Smooth blend", !mesh)] {
                    if button(ui, if on { Kind::Primary } else { Kind::Ghost }, None, name).clicked() && !on {
                        self.set_way3d(cx, id);
                    }
                }
            });
            row(ui, "Blender add-on", &["Connects Blender to Lightsmith on this computer. It has no online features. Install it once, then open Blender.".to_string()], |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if button(ui, Kind::Secondary, None, if busy { "Installing" } else { "Install Blender add-on" }).clicked() {
                        self.install_blender(cx);
                    }
                });
            });
        });
        heading(ui, "Add an MCP server");
        let presets: Vec<(String, String)> = m["presets"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), text(v, "name").to_string())).collect()).unwrap_or_default();
        card(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
                if !presets.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        let t = lightsmith_ui::theme_of(ui.ctx());
                        ui.label(RichText::new("Start from").size(SMALL).color(t.muted));
                        for (k, name) in &presets {
                            if button(ui, Kind::Ghost, None, name).clicked() {
                                self.use_preset(k);
                            }
                        }
                    });
                    if !self.mcp.preset_note.is_empty() {
                        let t = lightsmith_ui::theme_of(ui.ctx());
                        ui.label(RichText::new(&self.mcp.preset_note).size(SMALL).color(t.muted));
                    }
                }
                field(ui, "Name", &mut self.mcp.name, "My app");
                field(ui, "Program (stdio)", &mut self.mcp.program, "uvx");
                field_multi(ui, "Arguments, one per line", &mut self.mcp.args, "my-mcp-server", 2);
                field(ui, "Or address (HTTP)", &mut self.mcp.url, "http://127.0.0.1:8000/mcp");
                ui.add_space(SPACE[1]);
                if button(ui, Kind::Primary, None, "Add server").clicked() {
                    self.add_mcp(cx);
                }
                ui.add_space(SPACE[3]);
                field_multi(ui, "Or paste a setup (an mcpServers block from another app)", &mut self.mcp_paste, "{ \"mcpServers\": { ... } }", 3);
                ui.add_space(SPACE[1]);
                if button(ui, Kind::Secondary, None, "Add from setup").clicked() {
                    self.import_mcp(cx);
                }
            });
        });
    }

    fn schedules(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let now = now_ms();
        heading(ui, "Schedules");
        let sched = self.sched.clone();
        card(ui, |ui| {
            if sched.is_null() {
                hint(ui, "Loading schedules.");
                return;
            }
            if list(&sched, "list").is_empty() {
                hint(ui, "No schedules yet. Ask the assistant, for example \"every Monday at 9, tidy my Downloads\". It shows you the schedule before saving it.");
            }
            for e in list(&sched, "list") {
                let id = text(e, "id").to_string();
                let on = e["enabled"] == true;
                let mut detail = vec![text(e, "says").to_string()];
                if on && num(e.get("nextDue")) > 0 {
                    detail.push(format!("Next run {}", when(now, num(e.get("nextDue")))));
                }
                if e["lastResult"].is_object() {
                    detail.push(format!("Last run {}", if e["lastResult"]["ok"] == true { "started" } else { "did not run" }));
                }
                let task = text(&e["job"], "task").to_string();
                let lines = vec![detail.join(". "), task];
                let key = format!("sched:{id}");
                let armed = self.confirm.as_deref() == Some(key.as_str());
                row(ui, text(e, "name"), &lines, |ui| {
                    let mut on = on;
                    if switch(ui, &mut on).changed() {
                        self.set_schedule(cx, &id, on);
                    }
                    if button(ui, if armed { Kind::Danger } else { Kind::Ghost }, None, if armed { "Confirm remove" } else { "Remove" }).clicked() && self.second_click(&key) {
                        self.remove_schedule(cx, &id);
                    }
                });
            }
        });
        if text(&sched, "platform") == "win32" {
            card(ui, |ui| {
                let mut on = sched["windowsTask"] == true;
                let r = lightsmith_ui::widgets::setting_row(ui, "Run schedules while Lightsmith is closed", "Adds a Task Scheduler task for your account only. No administrator rights.", |ui| switch(ui, &mut on));
                if r.changed() {
                    self.set_wake_task(cx, on);
                }
            });
        }
    }
}

fn code_box(ui: &mut Ui, code: &str) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    egui::Frame::new().fill(t.surface2).corner_radius(egui::CornerRadius::same(RADIUS_CONTROL)).inner_margin(egui::Margin::same(SPACE[2] as i8))
        .outer_margin(egui::Margin::symmetric(SPACE[3] as i8, SPACE[1] as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().id_salt(code.len()).max_height(260.0).show(ui, |ui| {
                ui.label(RichText::new(code).monospace().size(SMALL).color(t.text));
            });
        });
}

impl Page for ToolsPage {
    fn id(&self) -> &'static str { PAGE }
    fn title(&self) -> &'static str { "Tools" }
    fn icon(&self) -> &'static str { "hand" }
    fn slot(&self) -> Slot { Slot::Footer }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        // Settings changed, a command finished, a file job ended: read the view again (only once the page was opened).
        if self.started && matches!(text(ev, "type"), "hands" | "run-end" | "files-done" | "settings-changed") {
            self.load(cx);
        }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) { self.reply(&r.tag, r.result, cx); }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        if !self.started {
            self.started = true;
            self.load(cx);
        }
        let t = lightsmith_ui::theme_of(ui.ctx());
        egui::Frame::new().inner_margin(egui::Margin::same(SPACE[4] as i8)).show(ui, |ui| {
            self.header(ui, cx);
            if let Some(e) = &self.load_error {
                ui.horizontal_wrapped(|ui| {
                    badge(ui, Status::Bad, "Failed");
                    ui.label(RichText::new(format!("Could not load tools: {e}")).size(SMALL).color(t.text));
                });
                if button(ui, Kind::Secondary, None, "Try again").clicked() {
                    self.load(cx);
                }
                return;
            }
            if self.view.is_null() {
                ui.horizontal(|ui| { badge(ui, Status::Busy, "Loading"); });
                return;
            }
            let names: Vec<&str> = Section::ALL.iter().map(|s| s.title()).collect();
            let front = Section::ALL.iter().position(|s| *s == self.section).unwrap_or(0);
            if let Some(i) = tabs(ui, &names, front) {
                self.section = Section::ALL[i];
                self.confirm = None;
            }
            ui.add_space(SPACE[2]);
            note_line(ui, &self.note);
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(880.0);
                self.needs_line(ui, self.section);
                match self.section {
                    Section::Folders => self.folders(ui, cx),
                    Section::Commands => self.commands(ui, cx),
                    Section::FileJobs => self.file_jobs(ui, cx),
                    Section::CustomTools => self.custom_tools(ui, cx),
                    Section::Mcp => self.mcp_servers(ui, cx),
                    Section::Schedules => self.schedules(ui, cx),
                }
                ui.add_space(SPACE[4]);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_endings_read_as_a_dot_and_a_word() {
        assert_eq!(run_status(&json!({ "code": 0 })), (Status::Ok, "Finished".into()));
        assert_eq!(run_status(&json!({ "code": 2 })), (Status::Bad, "Exit code 2".into()));
        assert_eq!(run_status(&json!({ "killed": "timeout", "code": null })), (Status::Warn, "Timed out".into()));
        assert_eq!(run_status(&json!({ "killed": "stopped" })), (Status::Warn, "Stopped".into()));
        assert_eq!(run_status(&json!({ "why": "refused" })), (Status::Bad, "Did not start".into()));
    }

    #[test]
    fn mcp_servers_say_where_they_stand() {
        assert_eq!(mcp_status(&json!({ "running": true })).1, "Running");
        assert_eq!(mcp_status(&json!({ "error": "no" })).0, Status::Bad);
        assert_eq!(mcp_status(&json!({ "checked": 5, "tools": [{}, {}] })), (Status::Ok, "2 tools".into()));
        assert_eq!(mcp_status(&json!({ "checked": 5, "tools": [{}] })).1, "1 tool");
        assert_eq!(mcp_status(&json!({})), (Status::Off, "Not checked".into()));
    }

    #[test]
    fn undo_says_what_it_could_not_do() {
        assert_eq!(undo_words(&json!({ "done": ["a"], "failed": [], "manual": [] })), "File job undone.");
        assert_eq!(undo_words(&json!({ "manual": ["a", "b"], "failed": ["c is gone"] })), "File job undone. 2 items went to the Recycle Bin; restore them from there. Could not undo: c is gone.");
    }

    #[test]
    fn a_tool_is_on_only_with_the_master_switch() {
        let v = json!({ "settings": { "enabled": false, "run": { "on": true } } });
        assert!(!tool_on(&v, "run"));
        let v = json!({ "settings": { "enabled": true, "run": { "on": true } } });
        assert!(tool_on(&v, "run") && !tool_on(&v, "mcp"));
    }

    #[test]
    fn command_lines_join_program_and_arguments() {
        assert_eq!(command_line(&json!({ "cmd": "npm", "args": ["run", "build"] })), "npm run build");
        assert_eq!(command_line(&json!({ "cmd": "make" })), "make");
    }
}
