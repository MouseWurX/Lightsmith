//! The Routines page: the routine list, a blueprint-style editor (boxes with pins, wired together), and for the
//! open routine its approval, runs and versions. Against the brain's `GET/POST /api/routines`.
//!
//! Canvas: drag a box by its body to move it; drag from a pin to another pin to wire them (white "then" pins say what
//! runs next, coloured pins carry a value into a field); drop a "then" wire on empty space to add a box there;
//! right-click the grid or press Add step to add a box; drag the grid to pan; the wheel zooms. Click a wire to select
//! it. Delete removes the selection; Ctrl+Z and Ctrl+Y undo and redo; Ctrl+S saves; Ctrl+D copies a box.
//!
//! Import takes an n8n workflow (exported from n8n, or a community template) or a routine saved from Lightsmith or
//! Bob, as `{ bringIn, start }`. The brain turns n8n steps into boxes; what it can't do becomes "Needs replacing"
//! boxes, and the routine comes in switched off until you approve it.
use crate::graph::{self, Tables};
use crate::{card, error_words, list, note_line, now_ms, num, text, when, Calls};
use egui::epaint::CubicBezierShape;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};
use lightsmith_shell::{Ctx, Page, Reply, Slot};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, heading, strong, Kind, Status};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const PAGE: &str = "routines";
/// Box width and row height on the grid, in grid units.
const BOX_W: f32 = 190.0;
const HEAD_H: f32 = 26.0;
const ROW_H: f32 = 20.0;
const PIN_R: f32 = 5.0;

/// What is picked on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub enum Sel {
    Node(String),
    /// An exec wire, by its source and out pin.
    Exec { from: String, out: String },
    /// A data wire: `src.pin` feeding `node`'s `field`.
    Data { node: String, field: String, src: String, pin: String },
}

/// A pin on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub enum Pin {
    /// The exec input at a box's top left.
    In(String),
    /// An exec out pin ("then", "yes", "failed").
    Exec(String, String),
    /// A data field's input, with its type.
    Field(String, String, String),
    /// A data out pin, with its type.
    Out(String, String, String),
}

enum Drag {
    Pan,
    Node { id: String, grab: Vec2, before: String },
    Wire { pin: Pin, from: Pos2 },
}

/// What came back from importing a file: the brain's report, the text (to import again with another start) and the
/// routine it made.
pub struct Imported { pub report: Value, pub text: String, pub id: String }

pub struct RoutinesPage {
    /// GET /api/routines: { on, label, list, nodes, tools, groups, pins, accepts, afterMail, outFolder }.
    pub all: Value,
    pub tables: Tables,
    /// The routine being edited (what Save sends).
    pub current: Option<Value>,
    saved: String,
    /// GET /api/routines?id=: { routine, versions, runs, running }.
    pub server: Value,
    /// A run drawn on the grid (the last one picked or the one running).
    pub run: Option<Value>,
    pub sel: Option<Sel>,
    pub pan: Vec2,
    pub zoom: f32,
    /// Where the canvas was drawn last frame, on screen.
    pub canvas_rect: Rect,
    fit_pending: bool,
    drag: Option<Drag>,
    undo: Vec<String>,
    redo: Vec<String>,
    /// Add-box menu: where on the grid, and the exec pin to wire it from.
    pub add_at: Option<(Pos2, Option<(String, String)>)>,
    add_screen: Pos2,
    pub import_open: bool,
    pub import_text: String,
    pub import_path: String,
    pub imported: Option<Imported>,
    pub import_start: String,
    pub approve_open: bool,
    pub confirm_delete: bool,
    /// The field the person was last typing in, so a value button knows where to go.
    last_field: Option<(String, String)>,
    edit_snapshot: bool,
    follow_until: Option<Instant>,
    last_poll: Option<Instant>,
    pub calls: Calls,
    pub note: Option<(Status, String)>,
    pub load_error: Option<String>,
    started: bool,
}

impl Default for RoutinesPage {
    fn default() -> Self { Self::new() }
}

/// A routine's state in the list: a dot and a word.
pub fn routine_status(r: &Value) -> (Status, String) {
    let problems = list(r, "problems").len();
    if !text(r, "paused").is_empty() {
        (Status::Warn, "Paused".into())
    } else if problems > 0 {
        (Status::Bad, format!("{problems} problem{}", if problems == 1 { "" } else { "s" }))
    } else if r["on"] == true {
        (Status::Ok, "On".into())
    } else if r["changedSinceOk"] == true {
        (Status::Warn, "Changed".into())
    } else if r["approved"] == true {
        (Status::Off, "Off".into())
    } else {
        (Status::Off, "Needs approval".into())
    }
}

/// A run's outcome: a dot and a word.
pub fn run_word(r: &Value) -> (Status, &'static str) {
    match text(r, "status") {
        "done" => (Status::Ok, "Done"),
        "running" => (Status::Busy, "Running"),
        "stopped" => (Status::Warn, "Stopped"),
        _ => (Status::Bad, "Failed"),
    }
}

fn hex(c: &str) -> Color32 {
    let h = c.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("80"), 16).unwrap_or(128);
    Color32::from_rgb(p(0), p(2), p(4))
}

/// A field's value, cut short for the box.
fn short(n: &Value, k: &str) -> String {
    let v = graph::field_text(n, k);
    let refs = graph::refs_in(&v);
    if refs.len() == 1 && v.trim() == format!("{{{{{}.{}}}}}", refs[0].node, refs[0].pin) {
        return format!("from {}.{}", refs[0].node, refs[0].pin);
    }
    let one_line = v.replace('\n', " ");
    if one_line.chars().count() > 22 { format!("{}...", one_line.chars().take(22).collect::<String>()) } else { one_line }
}

/// What each box kind does, in the app's words.
fn kind_what(k: &str) -> &'static str {
    match k {
        "trigger.manual" => "Starts only when you press Run now.",
        "trigger.time" => "Starts once, every day, on chosen weekdays, or every few minutes (5 or more).",
        "trigger.file" => "Starts when a new file matching the pattern appears in the folder.",
        "trigger.mail" => "Starts when a new email arrives that matches the sender and subject.",
        "trigger.page" => "Starts when the text on a web page changes. Checked every few hours.",
        "if" => "Goes one way or the other, by a test on a value.",
        "forEach" => "Runs the steps on its Each pin once for every item in a list, then Done.",
        "text" => "Makes text from words and values.",
        "lines" => "Splits text into a list, one item per line.",
        "wait" => "Waits a number of seconds (up to 3600).",
        "stop" => "Ends the run here, as finished or failed.",
        "tool" => "Uses one tool with the inputs you set. Its switch in Tools and permissions must be on.",
        "brain" => "Asks the model one question about some text. The model only answers; it uses no tools.",
        "out.file" => "Saves text as a file in this routine's results folder.",
        "out.made" => "Lists a file in Files.",
        "out.notice" => "Adds lines to the notice board.",
        "out.tap" => "Shows a desktop notification.",
        "out.chat" => "Writes a message in the Routines chat.",
        "note" => "A comment on the grid. It never runs, and changing it needs no new approval.",
        "todo" => "An imported step Lightsmith can't do. Replace or remove it before the routine can run.",
        _ => "",
    }
}

impl RoutinesPage {
    pub fn new() -> Self {
        RoutinesPage {
            all: Value::Null,
            tables: Tables::default(),
            current: None,
            saved: String::new(),
            server: Value::Null,
            run: None,
            sel: None,
            pan: Vec2::new(40.0, 40.0),
            zoom: 1.0,
            canvas_rect: Rect::NOTHING,
            fit_pending: false,
            drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
            add_at: None,
            add_screen: Pos2::ZERO,
            import_open: false,
            import_text: String::new(),
            import_path: String::new(),
            imported: None,
            import_start: String::new(),
            approve_open: false,
            confirm_delete: false,
            last_field: None,
            edit_snapshot: false,
            follow_until: None,
            last_poll: None,
            calls: Calls::default(),
            note: None,
            load_error: None,
            started: false,
        }
    }

    pub fn in_flight(&self) -> usize { self.calls.len() }

    pub fn dirty(&self) -> bool { self.current.as_ref().is_some_and(|c| c.to_string() != self.saved) }

    fn cur_id(&self) -> String { self.current.as_ref().map(|c| graph::id(c).to_string()).unwrap_or_default() }

    // ---- Calls ----

    pub fn load(&mut self, cx: &Ctx) { self.calls.get(cx, PAGE, "all", "/api/routines"); }

    /// Opens one routine (its view, runs and versions). Unsaved changes to the open one are dropped; the caller asks.
    pub fn open(&mut self, cx: &Ctx, id: &str) {
        self.calls.get(cx, PAGE, &format!("open:{id}"), &format!("/api/routines?id={}", enc(id)));
    }

    fn post(&mut self, cx: &Ctx, tag: &str, body: Value) {
        self.note = None;
        self.calls.post(cx, PAGE, &format!("act:{tag}"), "/api/routines", body);
    }

    pub fn create(&mut self, cx: &Ctx) { self.post(cx, "create", json!({ "create": "New routine" })); }

    pub fn save(&mut self, cx: &Ctx) {
        if let Some(c) = self.current.clone() {
            self.post(cx, "save", json!({ "save": c }));
        }
    }

    /// Approves the open routine as saved, which switches it on.
    pub fn approve(&mut self, cx: &Ctx) {
        let (id, hash) = (self.cur_id(), text(&self.server["routine"], "hash").to_string());
        self.post(cx, "approve", json!({ "approve": id, "hash": hash }));
    }

    pub fn set_on(&mut self, cx: &Ctx, on: bool) {
        let id = self.cur_id();
        self.post(cx, "on", json!({ "id": id, "on": on }));
    }

    pub fn run_now(&mut self, cx: &Ctx, test: bool) {
        let id = self.cur_id();
        self.post(cx, "run", if test { json!({ "test": id }) } else { json!({ "runNow": id }) });
    }

    pub fn stop(&mut self, cx: &Ctx) {
        let id = self.cur_id();
        self.post(cx, "stop", json!({ "stop": id }));
    }

    pub fn rollback(&mut self, cx: &Ctx, version: u64) {
        let id = self.cur_id();
        self.post(cx, "rollback", json!({ "rollback": id, "version": version }));
    }

    pub fn remove(&mut self, cx: &Ctx) {
        let id = self.cur_id();
        self.confirm_delete = false;
        self.post(cx, "remove", json!({ "remove": id }));
    }

    pub fn show_run(&mut self, cx: &Ctx, run: &str) {
        let id = self.cur_id();
        self.calls.get(cx, PAGE, &format!("run:{run}"), &format!("/api/routines?id={}&run={}", enc(&id), enc(run)));
    }

    /// Imports pasted text, or the file at the typed path (read here, on this computer, off the drawing thread).
    pub fn import(&mut self, cx: &Ctx) {
        let (text_in, path) = (self.import_text.trim().to_string(), crate::clean_path(&self.import_path));
        let again_ok = self.imported.is_some() && !self.import_start.is_empty();
        if text_in.is_empty() && path.is_empty() && !again_ok {
            self.note = Some((Status::Warn, "Paste a workflow or enter a file path first.".into()));
            return;
        }
        self.note = None;
        let start = self.import_start.clone();
        let again = self.imported.as_ref().map(|i| (i.text.clone(), i.id.clone()));
        // Calls::post can't read a file first, so this call is spawned here and tracked under the same tag.
        let tag = "act:import";
        if !self.calls.mark(tag) {
            return;
        }
        cx.spawn(PAGE, tag, move |b| {
            let body = match again {
                // Importing the same file again with another start: the first import goes away first.
                Some((t, old)) if !start.is_empty() => {
                    let _ = b.post("/api/routines", &json!({ "remove": old }));
                    t
                }
                _ if !text_in.is_empty() => text_in,
                _ => {
                    let meta = std::fs::metadata(&path).map_err(|_| format!("No file at {path}."))?;
                    if meta.len() > 900 * 1024 {
                        return Err("That file is too big to be a routine (over 900 KB).".into());
                    }
                    std::fs::read_to_string(&path).map_err(|e| format!("Could not read {path}: {e}"))?
                }
            };
            let v = b.post("/api/routines", &json!({ "bringIn": body, "start": start }))?;
            Ok(json!({ "answer": v, "text": body }))
        });
    }

    // ---- Editing (each change is undoable) ----

    fn snapshot(&mut self) {
        if let Some(c) = &self.current {
            self.undo.push(c.to_string());
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    pub fn change(&mut self, f: impl FnOnce(&Tables, &mut Value)) {
        self.snapshot();
        let t = self.tables.clone();
        if let Some(c) = self.current.as_mut() {
            f(&t, c);
        }
    }

    pub fn undo(&mut self) {
        if let (Some(prev), Some(c)) = (self.undo.pop(), self.current.as_mut()) {
            self.redo.push(c.to_string());
            *c = serde_json::from_str(&prev).unwrap_or(Value::Null);
        }
    }

    pub fn redo(&mut self) {
        if let (Some(next), Some(c)) = (self.redo.pop(), self.current.as_mut()) {
            self.undo.push(c.to_string());
            *c = serde_json::from_str(&next).unwrap_or(Value::Null);
        }
    }

    pub fn add(&mut self, kind: &str, tool: Option<&str>, at: Pos2, after: Option<(String, String)>) {
        let mut said = None;
        let mut new_id = String::new();
        self.change(|t, r| {
            let got = graph::add_node(t, r, kind, at.x, at.y, after.as_ref().map(|(a, b)| (a.as_str(), b.as_str())));
            new_id = match got {
                graph::Added::Plain(id) => id,
                graph::Added::ReplacedTrigger { id, old } => {
                    said = Some(format!("A routine has one trigger, so this one replaced {old}."));
                    id
                }
            };
            if let Some(tl) = tool {
                graph::set_field(r, &new_id, "tool", json!(tl));
            }
        });
        if let Some(s) = said {
            self.note = Some((Status::Warn, s));
        }
        self.sel = Some(Sel::Node(new_id));
    }

    pub fn remove_selected(&mut self) {
        let Some(s) = self.sel.take() else { return };
        self.change(|_, r| match &s {
            Sel::Node(id) => graph::remove_node(r, id),
            Sel::Exec { from, out } => graph::unwire_exec(r, from, out),
            Sel::Data { node, field, src, pin } => graph::unwire_data(r, node, field, src, pin),
        });
    }

    pub fn duplicate_selected(&mut self) {
        let Some(Sel::Node(id)) = self.sel.clone() else { return };
        let mut new = None;
        self.change(|_, r| new = graph::duplicate(r, &id));
        if let Some(n) = new {
            self.sel = Some(Sel::Node(n));
        }
    }

    /// Joins two pins, in whichever order they were dragged.
    pub fn connect(&mut self, a: &Pin, b: &Pin) {
        let t = self.tables.clone();
        let Some(mut r) = self.current.clone() else { return };
        let res: Result<(), String> = match (a, b) {
            (Pin::Exec(f, o), Pin::In(to)) | (Pin::In(to), Pin::Exec(f, o)) => graph::wire_exec(&t, &mut r, f, o, to).map_err(String::from),
            (Pin::Out(src, pin, pt), Pin::Field(dst, field, ft)) | (Pin::Field(dst, field, ft), Pin::Out(src, pin, pt)) => graph::wire_data(&t, &mut r, src, pin, pt, dst, field, ft),
            _ => Err("Those pins don't join. White pins join white pins; coloured pins join coloured pins.".into()),
        };
        match res {
            Ok(()) => {
                self.snapshot();
                self.current = Some(r);
            }
            Err(e) => self.note = Some((Status::Warn, e)),
        }
    }

    // ---- Replies ----

    pub fn reply(&mut self, tag: &str, r: Result<Value, String>, cx: &Ctx) {
        self.calls.done(tag);
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                let e = error_words(&e);
                if tag == "all" {
                    self.load_error = Some(e);
                } else if !tag.starts_with("poll:") {
                    self.note = Some((Status::Bad, e));
                }
                return;
            }
        };
        if tag == "all" {
            self.load_error = None;
            self.take_all(v);
            let id = self.cur_id();
            if id.is_empty() {
                if let Some(first) = list(&self.all, "list").first().map(|r| text(r, "id").to_string()) {
                    self.open(cx, &first);
                }
            } else if !list(&self.all, "list").iter().any(|r| text(r, "id") == id) {
                self.current = None;
                self.server = Value::Null;
            }
            return;
        }
        if let Some(id) = tag.strip_prefix("open:").or_else(|| tag.strip_prefix("poll:")) {
            let polling = tag.starts_with("poll:");
            let same = self.cur_id() == id;
            self.server = v.clone();
            if !polling || !same {
                let r = graph::strip(&v["routine"]);
                self.saved = r.to_string();
                self.current = Some(r);
                self.undo.clear();
                self.redo.clear();
                self.sel = None;
                self.run = None;
                self.approve_open = false;
                self.confirm_delete = false;
                self.fit_pending = true;
            }
            let running = text(&v, "running").to_string();
            if !running.is_empty() {
                self.show_run(cx, &running);
            }
            return;
        }
        if tag.starts_with("run:") {
            self.run = Some(v);
            return;
        }
        let Some(act) = tag.strip_prefix("act:") else { return };
        if act == "import" {
            let ans = &v["answer"];
            self.take_all(ans.clone());
            let id = text(&ans["routine"], "id").to_string();
            self.import_text.clear();
            self.import_path.clear();
            if ans["report"].is_object() {
                self.imported = Some(Imported { report: ans["report"].clone(), text: text(&v, "text").to_string(), id: id.clone() });
                self.import_start = text(&ans["report"], "start").to_string();
            } else {
                self.import_open = false;
                self.imported = None;
                self.note = Some((Status::Ok, "Imported, switched off. Check it, then approve it.".into()));
            }
            self.current = None;
            self.open(cx, &id);
            return;
        }
        self.take_all(v.clone());
        let routine = &v["routine"];
        match act {
            "create" => {
                self.current = None;
                self.open(cx, text(routine, "id"));
                self.note = Some((Status::Ok, "New routine. Add steps, save, then approve it.".into()));
            }
            "save" => {
                if let Some(c) = &self.current {
                    self.saved = c.to_string();
                }
                self.server["routine"] = routine.clone();
                self.note = Some(if routine["changedSinceOk"] == true {
                    (Status::Warn, "Saved. It changed since you approved it, so it needs your approval again before it runs.".into())
                } else {
                    (Status::Ok, "Saved.".into())
                });
                let id = self.cur_id();
                self.calls.get(cx, PAGE, &format!("poll:{id}"), &format!("/api/routines?id={}", enc(&id)));
            }
            "approve" => {
                self.approve_open = false;
                self.server["routine"] = routine.clone();
                self.note = Some((Status::Ok, "Approved and switched on.".into()));
            }
            "on" => {
                self.server["routine"] = routine.clone();
                self.note = Some((Status::Ok, if routine["on"] == true { "Switched on." } else { "Switched off." }.into()));
            }
            "run" => {
                self.note = Some((Status::Ok, "Running. Each step lights up on the grid as it runs.".into()));
                if let Some(run_id) = v["run"].get("id").and_then(Value::as_str) {
                    self.run = Some(v["run"].clone());
                    let _ = run_id;
                }
                self.follow_until = Some(Instant::now() + Duration::from_secs(120));
            }
            "stop" => {
                self.note = Some((Status::Ok, if v["stopped"] == true { "Stopped." } else { "Nothing was running." }.into()));
            }
            "rollback" => {
                let id = self.cur_id();
                self.current = None;
                self.open(cx, &id);
                self.note = Some((Status::Ok, "Restored that version.".into()));
            }
            "remove" => {
                self.current = None;
                self.server = Value::Null;
                self.saved.clear();
                if let Some(first) = list(&self.all, "list").first().map(|r| text(r, "id").to_string()) {
                    self.open(cx, &first);
                }
                self.note = Some((Status::Ok, "Routine deleted.".into()));
            }
            _ => {}
        }
    }

    /// Takes the whole routines view from any answer that carries one.
    fn take_all(&mut self, v: Value) {
        if v.get("list").is_some() && v.get("nodes").is_some() {
            self.tables = Tables::from_view(&v);
            let mut all = v;
            if let Some(o) = all.as_object_mut() {
                for k in ["routine", "run", "report", "stopped", "queued"] {
                    o.remove(k);
                }
            }
            self.all = all;
        }
    }

    // ---- Geometry ----

    fn rows_of(&self, n: &Value) -> usize {
        if graph::kind(n) == "note" {
            return 3;
        }
        let k = graph::kind(n);
        let fields = self.tables.fields_of(n).into_iter().filter(|(f, _)| !(k == "tool" && f == "tool")).count();
        self.tables.exec_outs(k).len() + fields + self.tables.outs_of(n).len()
    }

    fn box_rect(&self, n: &Value) -> Rect {
        let (x, y) = graph::pos(n);
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(BOX_W, HEAD_H + ROW_H * self.rows_of(n).max(1) as f32 + 6.0))
    }

    /// Every pin of a box with its grid position.
    fn pins_of(&self, n: &Value) -> Vec<(Pin, Pos2)> {
        let id = graph::id(n).to_string();
        let k = graph::kind(n);
        let r = self.box_rect(n);
        let mut out = Vec::new();
        if k == "note" {
            return out;
        }
        if self.tables.has_input(k) {
            out.push((Pin::In(id.clone()), Pos2::new(r.left(), r.top() + HEAD_H / 2.0)));
        }
        let mut y = r.top() + HEAD_H + ROW_H / 2.0 + 2.0;
        for o in self.tables.exec_outs(k) {
            out.push((Pin::Exec(id.clone(), o), Pos2::new(r.right(), y)));
            y += ROW_H;
        }
        for (f, t) in self.tables.fields_of(n).into_iter().filter(|(f, _)| !(k == "tool" && f == "tool")) {
            out.push((Pin::Field(id.clone(), f, t), Pos2::new(r.left(), y)));
            y += ROW_H;
        }
        for (p, t) in self.tables.outs_of(n) {
            out.push((Pin::Out(id.clone(), p, t), Pos2::new(r.right(), y)));
            y += ROW_H;
        }
        out
    }

    fn pin_pos(&self, r: &Value, want: &Pin) -> Option<Pos2> {
        let nid = match want { Pin::In(n) | Pin::Exec(n, _) | Pin::Field(n, _, _) | Pin::Out(n, _, _) => n };
        let n = graph::node(r, nid)?;
        self.pins_of(n).into_iter().find(|(p, _)| match (p, want) {
            (Pin::In(a), Pin::In(b)) => a == b,
            (Pin::Exec(a, o), Pin::Exec(b, q)) => a == b && o == q,
            (Pin::Field(a, f, _), Pin::Field(b, g, _)) => a == b && f == g,
            (Pin::Out(a, f, _), Pin::Out(b, g, _)) => a == b && f == g,
            _ => false,
        }).map(|x| x.1)
    }

    /// Every wire as (selection, from, to, colour, is exec).
    fn wire_list(&self, r: &Value) -> Vec<(Sel, Pos2, Pos2, Color32, bool)> {
        let mut out = Vec::new();
        let exec_c = hex(self.tables.pin_colour("exec"));
        for w in graph::wires(r) {
            let (from, o, to) = (text(w, "from"), text(w, "out"), text(w, "to"));
            if let (Some(a), Some(b)) = (self.pin_pos(r, &Pin::Exec(from.into(), o.into())), self.pin_pos(r, &Pin::In(to.into()))) {
                out.push((Sel::Exec { from: from.into(), out: o.into() }, a, b, exec_c, true));
            }
        }
        for n in graph::nodes(r) {
            let nid = graph::id(n);
            for (f, _) in self.tables.fields_of(n) {
                for rf in graph::refs_in(&graph::field_text(n, &f)) {
                    let Some(src) = graph::node(r, &rf.node) else { continue };
                    let Some((_, t)) = self.tables.outs_of(src).into_iter().find(|(p, _)| *p == rf.pin) else { continue };
                    if let (Some(a), Some(b)) = (self.pin_pos(r, &Pin::Out(rf.node.clone(), rf.pin.clone(), t.clone())), self.pin_pos(r, &Pin::Field(nid.into(), f.clone(), String::new()))) {
                        out.push((Sel::Data { node: nid.into(), field: f.clone(), src: rf.node.clone(), pin: rf.pin.clone() }, a, b, hex(self.tables.pin_colour(&t)), false));
                    }
                }
            }
        }
        out
    }

    /// Where a grid point is on screen, as last drawn.
    pub fn to_screen(&self, p: Pos2) -> Pos2 { self.canvas_rect.min + self.pan + p.to_vec2() * self.zoom }

    /// Where a box's pin is on screen, as last drawn: an exec out pin by name, or the exec input with "in".
    pub fn pin_on_screen(&self, node: &str, pin: &str) -> Option<Pos2> {
        let r = self.current.as_ref()?;
        let want = if pin == "in" { Pin::In(node.into()) } else { Pin::Exec(node.into(), pin.into()) };
        self.pin_pos(r, &want).map(|p| self.to_screen(p))
    }

    /// Puts every box in view.
    fn fit(&mut self, area: Rect) {
        let Some(r) = &self.current else { return };
        let ns = graph::nodes(r);
        if ns.is_empty() {
            self.pan = Vec2::new(40.0, 40.0);
            self.zoom = 1.0;
            return;
        }
        let mut b = self.box_rect(&ns[0]);
        for n in ns {
            b = b.union(self.box_rect(n));
        }
        let b = b.expand(30.0);
        self.zoom = (area.width() / b.width()).min(area.height() / b.height()).clamp(0.35, 1.25);
        self.pan = (area.size() - b.size() * self.zoom) / 2.0 - b.min.to_vec2() * self.zoom;
    }

    // ---- Drawing ----

    fn list_panel(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.horizontal(|ui| {
            if button(ui, Kind::Primary, None, "New routine").clicked() {
                self.create(cx);
            }
            if button(ui, Kind::Secondary, None, "Import").on_hover_text("Import an n8n workflow or a saved routine").clicked() {
                self.import_open = true;
                self.imported = None;
            }
        });
        ui.add_space(SPACE[2]);
        if self.all["on"] == false {
            ui.horizontal_wrapped(|ui| {
                badge(ui, Status::Off, "Off");
                ui.label(RichText::new("Routines is off in Settings, Tools and permissions, so routines don't start by themselves. You can still build and test them.").size(SMALL).color(t.muted));
            });
            ui.add_space(SPACE[1]);
        }
        let items = list(&self.all, "list").to_vec();
        if items.is_empty() {
            ui.label(RichText::new("No routines yet. A routine is a job you build from steps; once you approve it, it runs by itself.").size(SMALL).color(t.muted));
        }
        let cur = self.cur_id();
        ScrollArea::vertical().id_salt("routine-list").show(ui, |ui| {
            for r in &items {
                let id = text(r, "id").to_string();
                let on = id == cur;
                let (s, w) = routine_status(r);
                let resp = egui::Frame::new()
                    .fill(if on { t.surface2 } else { Color32::TRANSPARENT })
                    .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                    .inner_margin(egui::Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(text(r, "name")).size(BODY).color(t.text)).truncate());
                        ui.horizontal(|ui| { badge(ui, s, &w); });
                        ui.add(egui::Label::new(RichText::new(graph::sentence(text(r, "starts"))).size(CAPTION).color(t.muted)).truncate());
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() && !on {
                    if self.dirty() {
                        self.note = Some((Status::Warn, "Save or undo your changes before opening another routine.".into()));
                    } else {
                        self.open(cx, &id);
                    }
                }
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Ctx, area_for_fit: &mut bool) {
        let Some(c) = self.current.as_ref() else { return };
        let mut name = text(c, "name").to_string();
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut name).font(FontId::proportional(SUBTITLE)).desired_width(240.0));
            if r.changed() {
                if let Some(c) = self.current.as_mut() {
                    c["name"] = json!(name.chars().take(80).collect::<String>());
                }
            }
            let dirty = self.dirty();
            ui.add_enabled_ui(dirty, |ui| {
                if button(ui, Kind::Primary, None, if dirty { "Save changes" } else { "Saved" }).clicked() {
                    self.save(cx);
                }
            });
            ui.add_enabled_ui(!self.undo.is_empty(), |ui| { if button(ui, Kind::Ghost, None, "Undo").clicked() { self.undo(); } });
            ui.add_enabled_ui(!self.redo.is_empty(), |ui| { if button(ui, Kind::Ghost, None, "Redo").clicked() { self.redo(); } });
            if button(ui, Kind::Secondary, None, "Add step").clicked() {
                let at = (Pos2::new(200.0, 160.0) - self.pan) / self.zoom;
                self.add_at = Some((at, None));
                self.add_screen = ui.min_rect().left_bottom() + Vec2::new(0.0, 4.0);
            }
            if button(ui, Kind::Ghost, None, "Fit").clicked() {
                *area_for_fit = true;
            }
        });
    }

    fn canvas(&mut self, ui: &mut Ui) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let (area, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.canvas_rect = area;
        if self.fit_pending {
            self.fit(area);
            self.fit_pending = false;
        }
        let painter = ui.painter_at(area);
        painter.rect_filled(area, CornerRadius::same(RADIUS_PANEL), t.background);
        painter.rect_stroke(area, CornerRadius::same(RADIUS_PANEL), Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
        let z = self.zoom;
        let origin = area.min + self.pan;
        let to_screen = |p: Pos2| origin + p.to_vec2() * z;
        let to_world = |p: Pos2| ((p - origin) / z).to_pos2();
        // The grid.
        let step = 40.0 * z;
        if step > 8.0 {
            let grid_c = t.border.gamma_multiply(0.5);
            let mut x = area.left() + (self.pan.x.rem_euclid(step));
            while x < area.right() {
                painter.vline(x, area.y_range(), Stroke::new(1.0_f32, grid_c));
                x += step;
            }
            let mut y = area.top() + (self.pan.y.rem_euclid(step));
            while y < area.bottom() {
                painter.hline(area.x_range(), y, Stroke::new(1.0_f32, grid_c));
                y += step;
            }
        }
        let Some(r) = self.current.clone() else {
            painter.text(area.center(), Align2::CENTER_CENTER, "Pick a routine, or press New routine.", FontId::proportional(BODY), t.muted);
            return;
        };
        let problems: Vec<(String, String)> = list(&self.server["routine"], "problems").iter().map(|p| (text(p, "node").to_string(), text(p, "text").to_string())).collect();
        let states = self.run.as_ref().map(graph::run_states).unwrap_or_default();

        // Wires under the boxes.
        let wires = self.wire_list(&r);
        let curve = |a: Pos2, b: Pos2| {
            let dx = ((b.x - a.x).abs() / 2.0).max(40.0 * z);
            [a, Pos2::new(a.x + dx, a.y), Pos2::new(b.x - dx, b.y), b]
        };
        for (s, a, b, c, exec) in &wires {
            let picked = self.sel.as_ref() == Some(s);
            let w = if picked { 3.5 } else if *exec { 2.5 } else { 2.0 } * z.max(0.6);
            let col = if picked { t.accent } else { *c };
            painter.add(CubicBezierShape::from_points_stroke(curve(to_screen(*a), to_screen(*b)), false, Color32::TRANSPARENT, Stroke::new(w, col)));
        }

        // Boxes.
        let font = |s: f32| FontId::proportional((s * z).max(6.0));
        for n in graph::nodes(&r) {
            let nid = graph::id(n);
            let k = graph::kind(n);
            let br = self.box_rect(n);
            let sr = Rect::from_min_max(to_screen(br.min), to_screen(br.max));
            if !sr.intersects(area) {
                continue;
            }
            let picked = self.sel == Some(Sel::Node(nid.into()));
            let bad = problems.iter().any(|(p, _)| p == nid);
            let st = states.get(nid).copied();
            let rad = CornerRadius::same((8.0 * z).clamp(2.0, 8.0) as u8);
            painter.rect_filled(sr, rad, t.surface);
            let head = Rect::from_min_size(sr.min, Vec2::new(sr.width(), HEAD_H * z));
            painter.rect_filled(head, CornerRadius { nw: rad.nw, ne: rad.ne, sw: 0, se: 0 }, hex(self.tables.group_colour(k)));
            let title = graph::node_title(&self.tables, n);
            painter.text(head.left_center() + Vec2::new(12.0 * z, 0.0), Align2::LEFT_CENTER, &title, font(13.0), Color32::WHITE);
            painter.text(head.right_center() - Vec2::new(8.0 * z, 0.0), Align2::RIGHT_CENTER, nid, font(11.0), Color32::from_white_alpha(170));
            let edge = if picked { Stroke::new(2.5_f32, t.accent) } else if bad { Stroke::new(2.0_f32, t.danger) } else {
                match st { Some("ran") => Stroke::new(2.0_f32, t.success), Some("failed") => Stroke::new(2.0_f32, t.danger), Some("active") => Stroke::new(2.5_f32, t.warning), _ => Stroke::new(1.0_f32, t.border) }
            };
            painter.rect_stroke(sr, rad, edge, StrokeKind::Outside);
            if k == "note" {
                let txt: String = graph::field_text(n, "text").chars().take(120).collect();
                painter.text(Pos2::new(sr.left() + 8.0 * z, head.bottom() + 6.0 * z), Align2::LEFT_TOP, txt, font(12.0), t.text);
                continue;
            }
            // Row labels: exec outs, then fields (value on the right), then data outs.
            let mut y = br.top() + HEAD_H + ROW_H / 2.0 + 2.0;
            for o in self.tables.exec_outs(k) {
                let label = match o.as_str() { "then" => "Then".to_string(), x => graph::sentence(x) };
                painter.text(to_screen(Pos2::new(br.right() - 12.0, y)), Align2::RIGHT_CENTER, label, font(12.0), t.muted);
                y += ROW_H;
            }
            for (f, _) in self.tables.fields_of(n).into_iter().filter(|(f, _)| !(k == "tool" && f == "tool")) {
                painter.text(to_screen(Pos2::new(br.left() + 12.0, y)), Align2::LEFT_CENTER, &f, font(12.0), t.text);
                painter.text(to_screen(Pos2::new(br.right() - 10.0, y)), Align2::RIGHT_CENTER, short(n, &f), font(11.0), t.muted);
                y += ROW_H;
            }
            for (p, _) in self.tables.outs_of(n) {
                painter.text(to_screen(Pos2::new(br.right() - 12.0, y)), Align2::RIGHT_CENTER, &p, font(12.0), t.text);
                y += ROW_H;
            }
            for (p, pos) in self.pins_of(n) {
                let c = match &p { Pin::In(_) | Pin::Exec(..) => hex(self.tables.pin_colour("exec")), Pin::Field(_, _, ty) | Pin::Out(_, _, ty) => hex(self.tables.pin_colour(ty)) };
                let at = to_screen(pos);
                let filled = match &p {
                    Pin::Field(_, f, _) => !graph::refs_in(&graph::field_text(n, f)).is_empty(),
                    Pin::Exec(_, o) => graph::wires(&r).iter().any(|w| w["from"] == json!(nid) && w["out"] == json!(o)),
                    _ => true,
                };
                let rad = (PIN_R * z).max(3.0);
                if matches!(p, Pin::In(_) | Pin::Exec(..)) {
                    let pts = vec![at + Vec2::new(-rad, -rad), at + Vec2::new(rad, 0.0), at + Vec2::new(-rad, rad)];
                    painter.add(egui::Shape::convex_polygon(pts, if filled { c } else { t.surface }, Stroke::new(1.5_f32, c)));
                } else {
                    painter.circle(at, rad, if filled { c } else { t.surface }, Stroke::new(1.5_f32, c));
                }
            }
            if bad {
                painter.circle_filled(head.right_top() + Vec2::new(-2.0, 2.0), 6.0 * z.max(0.7), t.danger);
            }
        }

        // Input.
        let pointer = resp.interact_pointer_pos().or_else(|| resp.hover_pos());
        if resp.hovered() {
            let (scroll, zoom_d) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            let factor = if zoom_d != 1.0 { zoom_d } else if scroll.y != 0.0 { (1.0 + scroll.y / 400.0).clamp(0.8, 1.25) } else { 1.0 };
            if factor != 1.0 {
                if let Some(p) = resp.hover_pos() {
                    let w = to_world(p);
                    self.zoom = (self.zoom * factor).clamp(0.3, 2.0);
                    self.pan = p - area.min - w.to_vec2() * self.zoom;
                }
            }
        }
        let hit_pin = |me: &Self, p: Pos2| -> Option<Pin> {
            let w = to_world(p);
            let reach = (9.0 / z).max(6.0);
            graph::nodes(&r).iter().rev().flat_map(|n| me.pins_of(n)).find(|(_, at)| at.distance(w) <= reach).map(|x| x.0)
        };
        let hit_node = |me: &Self, p: Pos2| -> Option<String> {
            let w = to_world(p);
            graph::nodes(&r).iter().rev().find(|n| me.box_rect(n).contains(w)).map(|n| graph::id(n).to_string())
        };
        if resp.drag_started() {
            // Where the button went down, not where the pointer is once the drag is noticed.
            if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(pointer) {
                self.drag = Some(if let Some(pin) = hit_pin(self, p) {
                    let from = self.pin_pos(&r, &pin).unwrap_or(to_world(p));
                    Drag::Wire { pin, from }
                } else if let Some(id) = hit_node(self, p) {
                    let n = graph::node(&r, &id).unwrap();
                    let (x, y) = graph::pos(n);
                    self.sel = Some(Sel::Node(id.clone()));
                    Drag::Node { grab: to_world(p) - Pos2::new(x, y), id, before: r.to_string() }
                } else {
                    Drag::Pan
                });
            }
        }
        if resp.dragged() {
            match &self.drag {
                Some(Drag::Pan) => self.pan += resp.drag_delta(),
                Some(Drag::Node { id, grab, .. }) => {
                    if let (Some(p), Some(c)) = (pointer, self.current.as_mut()) {
                        let w = to_world(p) - *grab;
                        graph::move_node(c, id, w.x, w.y);
                    }
                }
                Some(Drag::Wire { pin, from }) => {
                    if let Some(p) = pointer {
                        let a = to_screen(*from);
                        let (s, e) = if matches!(pin, Pin::In(_) | Pin::Field(..)) { (p, a) } else { (a, p) };
                        let c = match pin { Pin::Field(_, _, ty) | Pin::Out(_, _, ty) => hex(self.tables.pin_colour(ty)), _ => hex(self.tables.pin_colour("exec")) };
                        painter.add(CubicBezierShape::from_points_stroke(curve(s, e), false, Color32::TRANSPARENT, Stroke::new(2.0_f32, c)));
                    }
                }
                None => {}
            }
        }
        if resp.drag_stopped() {
            match self.drag.take() {
                Some(Drag::Node { before, .. }) => {
                    if self.current.as_ref().is_some_and(|c| c.to_string() != before) {
                        self.undo.push(before);
                        self.redo.clear();
                    }
                }
                Some(Drag::Wire { pin, .. }) => {
                    if let Some(p) = pointer {
                        let target = hit_pin(self, p).or_else(|| match &pin {
                            // A "then" wire dropped anywhere on a box goes into it.
                            Pin::Exec(..) => hit_node(self, p).map(Pin::In),
                            _ => None,
                        });
                        match (target, &pin) {
                            (Some(tp), _) => self.connect(&pin, &tp),
                            (None, Pin::Exec(f, o)) => {
                                self.add_at = Some((to_world(p), Some((f.clone(), o.clone()))));
                                self.add_screen = p;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        if resp.clicked() {
            if let Some(p) = pointer {
                self.add_at = None;
                self.sel = if let Some(id) = hit_node(self, p) {
                    Some(Sel::Node(id))
                } else {
                    // The nearest wire within a few pixels.
                    let mut best: Option<(f32, Sel)> = None;
                    for (s, a, b, _, _) in &wires {
                        let pts = curve(to_screen(*a), to_screen(*b));
                        let bz = CubicBezierShape::from_points_stroke(pts, false, Color32::TRANSPARENT, Stroke::NONE);
                        for i in 0..=24 {
                            let d = bz.sample(i as f32 / 24.0).distance(p);
                            if d < 7.0 && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                                best = Some((d, s.clone()));
                            }
                        }
                    }
                    best.map(|x| x.1)
                };
            }
        }
        if resp.secondary_clicked() {
            if let Some(p) = pointer {
                self.add_at = Some((to_world(p), None));
                self.add_screen = p;
            }
        }
        // Keys, when no text field has the focus.
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing && resp.hovered() || (!typing && self.sel.is_some()) {
            let (del, undo, redo, dup) = ui.input(|i| (
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                i.modifiers.command && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                i.modifiers.command && i.key_pressed(egui::Key::D),
            ));
            if del { self.remove_selected(); }
            if undo { self.undo(); }
            if redo { self.redo(); }
            if dup { self.duplicate_selected(); }
        }
        // The legend.
        painter.text(area.left_bottom() + Vec2::new(10.0, -8.0), Align2::LEFT_BOTTOM, "Drag pins to wire. Right-click to add a step. Wheel to zoom. Delete removes the selection.", FontId::proportional(CAPTION), t.muted);
    }

    fn add_menu(&mut self, ctx: &egui::Context) {
        let Some((at, after)) = self.add_at.clone() else { return };
        let palette = self.tables.palette();
        let tools: Vec<(String, String)> = self.tables.tools.keys().map(|k| (k.clone(), graph::tool_label(&self.tables, k).to_string())).collect();
        let mut pick: Option<(String, Option<String>)> = None;
        let mut close = false;
        let area = egui::Area::new(egui::Id::new("routine-add-menu")).order(egui::Order::Foreground).fixed_pos(self.add_screen).show(ctx, |ui| {
            let t = lightsmith_ui::theme_of(ui.ctx());
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(240.0);
                ui.horizontal(|ui| {
                    ui.label(strong("Add a step", BODY).color(t.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Kind::Ghost, None, "Close").clicked() {
                            close = true;
                        }
                    });
                });
                ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for (g, items) in &palette {
                        ui.label(RichText::new(g).size(CAPTION).color(t.muted));
                        for (k, label) in items {
                            if k == "tool" {
                                for (tk, tl) in &tools {
                                    if ui.selectable_label(false, format!("Tool: {tl}")).clicked() {
                                        pick = Some((k.clone(), Some(tk.clone())));
                                    }
                                }
                            } else if ui.selectable_label(false, label).clicked() {
                                pick = Some((k.clone(), None));
                            }
                        }
                        ui.add_space(SPACE[0]);
                    }
                });
            });
        });
        if let Some((k, tool)) = pick {
            self.add_at = None;
            self.add(&k, tool.as_deref(), at, after);
        } else if close || (area.response.clicked_elsewhere() && !ctx.input(|i| i.pointer.secondary_clicked())) {
            self.add_at = None;
        }
    }

    fn inspector(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        match self.sel.clone() {
            Some(Sel::Node(id)) if self.current.as_ref().and_then(|r| graph::node(r, &id)).is_some() => self.node_panel(ui, &id),
            Some(Sel::Exec { from, out }) => self.wire_panel(ui, &format!("After {from} ({}), the step it leads to runs next.", out), true),
            Some(Sel::Data { node, field, src, pin }) => self.wire_panel(ui, &format!("Carries {src}.{pin} into {node}'s {field}."), false),
            _ => self.routine_panel(ui, cx),
        }
    }

    fn wire_panel(&mut self, ui: &mut Ui, what: &str, exec: bool) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.label(strong(if exec { "Then wire" } else { "Value wire" }, SUBTITLE).color(t.text));
        ui.label(RichText::new(what).size(SMALL).color(t.muted));
        ui.add_space(SPACE[2]);
        if button(ui, Kind::Secondary, None, "Remove wire").clicked() {
            self.remove_selected();
        }
    }

    fn node_panel(&mut self, ui: &mut Ui, id: &str) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(n) = self.current.as_ref().and_then(|r| graph::node(r, id)).cloned() else { return };
        let k = graph::kind(&n).to_string();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(2), hex(self.tables.group_colour(&k)));
            ui.label(strong(&graph::node_title(&self.tables, &n), SUBTITLE).color(t.text));
            ui.label(RichText::new(id).size(SMALL).color(t.muted));
        });
        if let Some(was) = n.get("note").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            ui.label(RichText::new(format!("Imported as \"{was}\".")).size(SMALL).color(t.muted));
        }
        if k == "todo" {
            ui.label(RichText::new(format!("{}: {}", graph::field_str(&n, "was"), graph::field_str(&n, "why"))).size(SMALL).color(t.danger));
        }
        let mut what = kind_what(&k).to_string();
        if k == "tool" {
            if let Some(tl) = self.tables.tools.get(graph::field_str(&n, "tool")) {
                what = format!("{} {what}", if tl["risk"] == "look" { "Only reads; tried twice if it fails." } else { "Changes something; listed for your approval, and never retried." });
            }
        }
        ui.label(RichText::new(what).size(SMALL).color(t.muted));
        for (p, words) in list(&self.server["routine"], "problems").iter().filter(|p| text(p, "node") == id).map(|p| (p, text(p, "text"))) {
            let _ = p;
            ui.horizontal_wrapped(|ui| {
                badge(ui, Status::Bad, "Problem");
                ui.label(RichText::new(words).size(SMALL).color(t.text));
            });
        }
        ui.add_space(SPACE[2]);
        let fields = self.tables.fields_of(&n);
        for (f, ty) in fields {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, hex(self.tables.pin_colour(&ty)));
                ui.label(RichText::new(&f).size(SMALL).color(t.text));
                let tl = self.tables.pins.get(&ty).and_then(|p| p.get("label")).and_then(Value::as_str).unwrap_or(&ty).to_string();
                ui.label(RichText::new(tl).size(CAPTION).color(t.muted));
            });
            let cur = graph::field_text(&n, &f);
            let has_ref = !graph::refs_in(&cur).is_empty();
            if k == "tool" && f == "tool" {
                let mut pick = cur.clone();
                let label = if pick.is_empty() { "Pick a tool".to_string() } else { graph::tool_label(&self.tables, &pick).to_string() };
                let tools: Vec<(String, String, bool)> = self.tables.tools.iter().map(|(name, x)| (name.clone(), graph::tool_label(&self.tables, name).to_string(), x["risk"] != "look")).collect();
                egui::ComboBox::from_id_salt(("tool", id)).selected_text(label).width(ui.available_width()).show_ui(ui, |ui| {
                    for (name, l, changes) in &tools {
                        ui.selectable_value(&mut pick, name.clone(), if *changes { format!("{l} (changes things)") } else { l.clone() });
                    }
                });
                if pick != cur {
                    self.change(|_, r| graph::set_field(r, id, "tool", json!(pick)));
                }
            } else if let Some(opts) = graph::choices(&n, &f) {
                let mut pick = cur.clone();
                let label = opts.iter().find(|(v, _)| *v == pick).map(|x| x.1).unwrap_or("Pick one");
                egui::ComboBox::from_id_salt((id, f.as_str())).selected_text(label).width(ui.available_width()).show_ui(ui, |ui| {
                    for (v, l) in opts {
                        ui.selectable_value(&mut pick, v.to_string(), *l);
                    }
                });
                if pick != cur {
                    self.change(|_, r| graph::set_field(r, id, &f, json!(pick)));
                }
            } else if ty == "yesno" && !has_ref {
                let mut on = n["f"][&f] == true || cur == "true";
                if ui.checkbox(&mut on, "Yes").changed() {
                    self.change(|_, r| graph::set_field(r, id, &f, json!(on)));
                }
            } else if ty == "list" && !has_ref {
                ui.label(RichText::new("Wire a list into this pin.").size(SMALL).color(t.muted));
            } else {
                let mut s = cur.clone();
                let rows = if ["text", "content", "question", "input", "sql"].contains(&f.as_str()) { 3 } else { 1 };
                let resp = ui.add(egui::TextEdit::multiline(&mut s).desired_rows(rows).desired_width(f32::INFINITY).hint_text(graph::placeholder(&n, &f)));
                if resp.gained_focus() {
                    self.last_field = Some((id.to_string(), f.clone()));
                    self.edit_snapshot = false;
                }
                if resp.changed() {
                    if !self.edit_snapshot {
                        self.snapshot();
                        self.edit_snapshot = true;
                    }
                    let v = if ty == "number" { s.trim().parse::<f64>().map(|x| json!(x)).unwrap_or(json!(s)) } else { json!(s) };
                    if let Some(r) = self.current.as_mut() {
                        graph::set_field(r, id, &f, v);
                    }
                }
            }
            ui.add_space(SPACE[1]);
        }
        if let Some(r) = &self.current {
            let values = graph::values_for(&self.tables, r, id);
            if !values.is_empty() {
                heading(ui, "Values you can use");
                ui.label(RichText::new("Click one to add it to the field you were last in, or drag a wire from its pin.").size(CAPTION).color(t.muted));
                let mut insert = None;
                ui.horizontal_wrapped(|ui| {
                    for (rf, label, ty) in &values {
                        let b = egui::Button::new(RichText::new(label).size(CAPTION)).stroke(Stroke::new(1.0_f32, hex(self.tables.pin_colour(ty))));
                        if ui.add(b).clicked() {
                            insert = Some(rf.clone());
                        }
                    }
                });
                if let (Some(rf), Some((nid, f))) = (insert.clone(), self.last_field.clone()) {
                    if nid == id {
                        self.change(|_, r| {
                            let old = graph::node(r, &nid).map(|n| graph::field_text(n, &f)).unwrap_or_default();
                            graph::set_field(r, &nid, &f, json!(if old.is_empty() { rf } else { format!("{old} {rf}") }));
                        });
                    }
                } else if insert.is_some() {
                    self.note = Some((Status::Warn, "Click in a field first, then on the value.".into()));
                }
            }
        }
        if let Some(run) = &self.run {
            let step = run.get("steps").and_then(Value::as_array).and_then(|s| s.iter().rev().find(|x| text(x, "node") == id)).cloned();
            heading(ui, "Last run");
            match step {
                None => { ui.label(RichText::new("Not run yet.").size(SMALL).color(t.muted)); }
                Some(s) => {
                    ui.horizontal(|ui| {
                        badge(ui, if s["ok"] == true { Status::Ok } else { Status::Bad }, if s["ok"] == true { "Ran" } else { "Failed" });
                        if let Some(ms) = s.get("ms").and_then(Value::as_f64) {
                            ui.label(RichText::new(format!("{:.1} s", ms / 1000.0)).size(SMALL).color(t.muted));
                        }
                    });
                    if !text(&s, "error").is_empty() {
                        ui.label(RichText::new(text(&s, "error")).size(SMALL).color(t.danger));
                    }
                    if let Some(o) = s.get("out").and_then(Value::as_object) {
                        for (k, v) in o {
                            let shown = match v { Value::String(x) => x.clone(), Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join("\n"), x => x.to_string() };
                            ui.label(RichText::new(k).size(CAPTION).color(t.muted));
                            ui.label(RichText::new(shown.chars().take(2000).collect::<String>()).monospace().size(CAPTION).color(t.text));
                        }
                    }
                }
            }
        }
        ui.add_space(SPACE[2]);
        ui.horizontal(|ui| {
            if button(ui, Kind::Secondary, None, "Duplicate").clicked() {
                self.duplicate_selected();
            }
            if button(ui, Kind::Ghost, None, "Remove step").clicked() {
                self.remove_selected();
            }
        });
    }

    fn routine_panel(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(c) = self.current.clone() else {
            ui.label(RichText::new("No routine open").size(SUBTITLE).color(t.text));
            ui.label(RichText::new("Press New routine to make one. You build it from steps wired together; the assistant never makes or changes a routine itself.").size(SMALL).color(t.muted));
            return;
        };
        let v = self.server["routine"].clone();
        let dirty = self.dirty();
        let (s, w) = routine_status(&v);
        ui.horizontal(|ui| {
            ui.label(strong(text(&c, "name"), SUBTITLE).color(t.text));
            badge(ui, s, &w);
        });
        if !text(&v, "starts").is_empty() {
            ui.label(RichText::new(graph::sentence(text(&v, "starts"))).size(SMALL).color(t.muted));
        }
        if !text(&v, "paused").is_empty() {
            ui.label(RichText::new(text(&v, "paused")).size(SMALL).color(t.warning));
        }
        ui.add_space(SPACE[1]);
        let mut what = text(&c, "what").to_string();
        ui.label(RichText::new("Description").size(CAPTION).color(t.muted));
        let r = ui.add(egui::TextEdit::multiline(&mut what).desired_rows(2).desired_width(f32::INFINITY).hint_text("What this routine is for"));
        if r.gained_focus() { self.edit_snapshot = false; }
        if r.changed() {
            if !self.edit_snapshot { self.snapshot(); self.edit_snapshot = true; }
            if let Some(c) = self.current.as_mut() { c["what"] = json!(what.chars().take(600).collect::<String>()); }
        }
        ui.add_space(SPACE[2]);
        let problems = list(&v, "problems").to_vec();
        let can_run = v["approved"] == true && !dirty && self.all["on"] == true;
        ui.horizontal_wrapped(|ui| {
            if v["on"] == true && !dirty {
                if button(ui, Kind::Secondary, None, "Switch off").clicked() {
                    self.set_on(cx, false);
                }
            } else if v["approved"] == true && !dirty {
                if button(ui, Kind::Primary, None, "Switch on").clicked() {
                    self.set_on(cx, true);
                }
            } else {
                ui.add_enabled_ui(!dirty && problems.is_empty(), |ui| {
                    if button(ui, Kind::Primary, None, "Review and approve").on_disabled_hover_text(if dirty { "Save your changes first." } else { "Fix the problems first." }).clicked() {
                        self.approve_open = true;
                    }
                });
            }
            ui.add_enabled_ui(can_run, |ui| {
                if button(ui, Kind::Secondary, None, "Run now").on_disabled_hover_text(if self.all["on"] != true { "Turn on Routines in Settings, Tools and permissions." } else { "Approve it first." }).clicked() {
                    self.run_now(cx, false);
                }
            });
            ui.add_enabled_ui(!dirty && problems.is_empty(), |ui| {
                if button(ui, Kind::Ghost, None, "Test").on_hover_text("Runs once with sample input. Steps that change things only say what they would do.").clicked() {
                    self.run_now(cx, true);
                }
            });
            if self.run.as_ref().is_some_and(|r| r["status"] == "running") && button(ui, Kind::Danger, None, "Stop").clicked() {
                self.stop(cx);
            }
        });
        if self.approve_open {
            ui.add_space(SPACE[2]);
            card(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
                    ui.label(strong("Approve this routine", BODY).color(t.text));
                    ui.label(RichText::new("Once approved and on, it runs by itself and may:").size(SMALL).color(t.muted));
                    let lines = list(&v, "lines").to_vec();
                    if lines.is_empty() {
                        ui.label(RichText::new("Only read and report. No step changes anything.").size(SMALL).color(t.text));
                    }
                    for l in &lines {
                        let words = if l.is_string() { l.as_str().unwrap_or("").to_string() } else { text(l, "text").to_string() };
                        ui.label(RichText::new(format!("- {words}")).size(SMALL).color(t.text));
                    }
                    ui.label(RichText::new("Any later change to its steps needs your approval again.").size(CAPTION).color(t.muted));
                    ui.add_space(SPACE[1]);
                    ui.horizontal(|ui| {
                        if button(ui, Kind::Primary, None, "Approve and switch on").clicked() {
                            self.approve(cx);
                        }
                        if button(ui, Kind::Ghost, None, "Cancel").clicked() {
                            self.approve_open = false;
                        }
                    });
                });
            });
        }
        heading(ui, &format!("Problems ({})", problems.len()));
        if problems.is_empty() {
            ui.label(RichText::new(if dirty { "Save to check your changes." } else { "None." }).size(SMALL).color(t.muted));
        }
        for p in &problems {
            let node = text(p, "node").to_string();
            let r = ui.add(egui::Label::new(RichText::new(if node.is_empty() { text(p, "text").to_string() } else { format!("{node}: {}", text(p, "text")) }).size(SMALL).color(t.danger)).sense(Sense::click()));
            if r.clicked() && !node.is_empty() {
                self.sel = Some(Sel::Node(node));
            }
        }
        let now = now_ms();
        heading(ui, "Runs");
        let runs = list(&self.server, "runs").to_vec();
        if runs.is_empty() {
            ui.label(RichText::new("No runs yet.").size(SMALL).color(t.muted));
        }
        for r in runs.iter().take(15) {
            let rid = text(r, "id").to_string();
            let (s, w) = run_word(r);
            let shown = self.run.as_ref().is_some_and(|x| text(x, "id") == rid);
            ui.horizontal(|ui| {
                badge(ui, s, w);
                let label = format!("{}{}", when(now, num(r.get("startedAt"))), if r["dry"] == true { ", test" } else { "" });
                if ui.selectable_label(shown, label).clicked() {
                    if shown { self.run = None; } else { self.show_run(cx, &rid); }
                }
            });
            if !text(r, "error").is_empty() {
                ui.label(RichText::new(text(r, "error")).size(CAPTION).color(t.muted));
            }
        }
        heading(ui, "Versions");
        let versions = list(&self.server, "versions").to_vec();
        if versions.is_empty() {
            ui.label(RichText::new("Saved versions are listed here.").size(SMALL).color(t.muted));
        }
        for (i, x) in versions.iter().take(10).enumerate() {
            let n = num(x.get("n"));
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Version {n}")).size(SMALL).color(t.text));
                ui.label(RichText::new(format!("{}, {} steps", when(now, num(x.get("at"))), num(x.get("nodes")))).size(CAPTION).color(t.muted));
                if i == 0 {
                    ui.label(RichText::new("Current").size(CAPTION).color(t.muted));
                } else if button(ui, Kind::Ghost, None, "Restore").clicked() {
                    self.rollback(cx, n);
                }
            });
        }
        if !text(&self.all, "outFolder").is_empty() {
            heading(ui, "Results folder");
            let sep = if text(&self.all, "outFolder").contains('\\') { "\\" } else { "/" };
            ui.label(RichText::new(format!("{}{sep}{}", text(&self.all, "outFolder"), text(&c, "name"))).size(SMALL).color(t.muted));
        }
        ui.add_space(SPACE[3]);
        if self.confirm_delete {
            ui.horizontal(|ui| {
                if button(ui, Kind::Danger, None, "Delete routine").clicked() {
                    self.remove(cx);
                }
                if button(ui, Kind::Ghost, None, "Cancel").clicked() {
                    self.confirm_delete = false;
                }
            });
        } else if button(ui, Kind::Ghost, None, "Delete routine").clicked() {
            self.confirm_delete = true;
        }
    }

    fn import_panel(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(strong("Import a routine", SUBTITLE).color(t.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, Kind::Ghost, None, "Close").clicked() {
                    self.import_open = false;
                    self.imported = None;
                }
            });
        });
        if let Some(im) = &self.imported {
            let rep = im.report.clone();
            ui.label(RichText::new(format!("Imported \"{}\", switched off.", text(&rep, "name"))).size(BODY).color(t.text));
            for l in list(&rep, "lines") {
                ui.label(RichText::new(l.as_str().unwrap_or("")).size(SMALL).color(t.muted));
            }
            let starts: Vec<String> = list(&rep, "starts").iter().filter_map(Value::as_str).map(String::from).collect();
            if starts.len() > 1 {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("It has {} starts. Start with", starts.len())).size(SMALL).color(t.text));
                    egui::ComboBox::from_id_salt("import-start").selected_text(self.import_start.clone()).show_ui(ui, |ui| {
                        for s in &starts {
                            ui.selectable_value(&mut self.import_start, s.clone(), s);
                        }
                    });
                    if button(ui, Kind::Secondary, None, "Use this start").clicked() {
                        self.import(cx);
                    }
                });
            }
            for (title, key) in [("Needs fixing", "todo"), ("Works differently", "changed"), ("Left out", "dropped")] {
                let items = list(&rep, key);
                if items.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(format!("{title} ({})", items.len())).default_open(key == "todo").show(ui, |ui| {
                    for x in items {
                        let step = text(x, "step");
                        ui.label(RichText::new(if step.is_empty() { text(x, "text").to_string() } else { format!("{step}: {}", text(x, "text")) }).size(SMALL).color(t.text));
                    }
                });
            }
            ui.add_space(SPACE[1]);
            if button(ui, Kind::Primary, None, "Review it").clicked() {
                self.import_open = false;
                self.imported = None;
            }
            return;
        }
        ui.label(RichText::new("Import an n8n workflow (exported from n8n, or a community template) or a routine saved from Lightsmith. Steps that can't run here become Needs replacing steps, and nothing runs until you approve it. Credentials are never read.").size(SMALL).color(t.muted));
        ui.add_space(SPACE[1]);
        crate::field(ui, "File path", &mut self.import_path, "Path of the .json file");
        ui.add_space(SPACE[1]);
        crate::field_multi(ui, "Or paste it here", &mut self.import_text, "{ \"nodes\": [...], \"connections\": {...} }", 6);
        ui.add_space(SPACE[1]);
        let busy = self.calls.busy("act:import");
        ui.add_enabled_ui(!busy, |ui| {
            if button(ui, Kind::Primary, None, if busy { "Importing" } else { "Import" }).clicked() {
                self.import_start.clear();
                self.import(cx);
            }
        });
    }

    /// While a run is being followed, reads the routine again every 2 s.
    fn poll(&mut self, cx: &Ctx, ctx: &egui::Context) {
        let following = self.follow_until.is_some_and(|u| Instant::now() < u) || self.run.as_ref().is_some_and(|r| r["status"] == "running");
        if !following || self.current.is_none() {
            self.follow_until = None;
            return;
        }
        if self.last_poll.is_none_or(|p| p.elapsed() >= Duration::from_secs(2)) {
            self.last_poll = Some(Instant::now());
            let id = self.cur_id();
            self.calls.get(cx, PAGE, &format!("poll:{id}"), &format!("/api/routines?id={}", enc(&id)));
            if self.run.as_ref().is_some_and(|r| r["status"] == "running") {
                if let Some(rid) = self.run.as_ref().map(|r| text(r, "id").to_string()) {
                    self.show_run(cx, &rid);
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// Percent-encodes a query value.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

impl Page for RoutinesPage {
    fn id(&self) -> &'static str { PAGE }
    fn title(&self) -> &'static str { "Routines" }
    fn icon(&self) -> &'static str { "routines" }
    fn slot(&self) -> Slot { Slot::Footer }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        if self.started && matches!(text(ev, "type"), "routine-post" | "hands" | "settings-changed") {
            self.load(cx);
        }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) { self.reply(&r.tag, r.result, cx); }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        if !self.started {
            self.started = true;
            self.load(cx);
        }
        self.poll(cx, ui.ctx());
        let t = lightsmith_ui::theme_of(ui.ctx());
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) && self.dirty() {
            self.save(cx);
        }
        egui::Frame::new().inner_margin(egui::Margin::same(SPACE[4] as i8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong("Routines", TITLE).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, Kind::Ghost, None, "Refresh").clicked() {
                        if self.dirty() {
                            self.note = Some((Status::Warn, "Save or undo your changes first.".into()));
                        } else {
                            self.load(cx);
                            let id = self.cur_id();
                            if !id.is_empty() {
                                self.current = None;
                                self.open(cx, &id);
                            }
                        }
                    }
                });
            });
            ui.label(RichText::new("Jobs you build from steps. Once approved, a routine runs by itself; the model is used only in Ask the model steps.").size(SMALL).color(t.muted));
            ui.add_space(SPACE[2]);
            note_line(ui, &self.note);
            if let Some(e) = self.load_error.clone() {
                ui.horizontal_wrapped(|ui| {
                    badge(ui, Status::Bad, "Failed");
                    ui.label(RichText::new(format!("Could not load routines: {e}")).size(SMALL).color(t.text));
                });
                if button(ui, Kind::Secondary, None, "Try again").clicked() {
                    self.load(cx);
                }
                return;
            }
            if self.all.is_null() {
                badge(ui, Status::Busy, "Loading");
                return;
            }
            let h = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(220.0, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(220.0);
                    ui.set_max_width(220.0);
                    self.list_panel(ui, cx);
                });
                ui.add_space(SPACE[2]);
                let side_w = 320.0;
                let mid_w = (ui.available_width() - side_w - SPACE[2]).max(300.0);
                ui.vertical(|ui| {
                    ui.set_width(mid_w);
                    ui.set_height(h);
                    if self.import_open {
                        ScrollArea::vertical().id_salt("import").show(ui, |ui| self.import_panel(ui, cx));
                        return;
                    }
                    let mut fit = false;
                    self.toolbar(ui, cx, &mut fit);
                    ui.add_space(SPACE[1]);
                    if fit {
                        self.fit_pending = true;
                    }
                    self.canvas(ui);
                });
                ui.add_space(SPACE[2]);
                ui.allocate_ui_with_layout(Vec2::new(side_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(side_w);
                    ui.set_max_width(side_w);
                    ScrollArea::vertical().id_salt("routine-side").show(ui, |ui| {
                        ui.set_width(side_w - 12.0);
                        self.inspector(ui, cx);
                    });
                });
            });
        });
        self.add_menu(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_states_read_as_a_dot_and_a_word() {
        assert_eq!(routine_status(&json!({ "on": true, "approved": true, "problems": [] })), (Status::Ok, "On".into()));
        assert_eq!(routine_status(&json!({ "approved": true, "problems": [] })), (Status::Off, "Off".into()));
        assert_eq!(routine_status(&json!({ "changedSinceOk": true, "problems": [] })), (Status::Warn, "Changed".into()));
        assert_eq!(routine_status(&json!({ "problems": [{}, {}] })), (Status::Bad, "2 problems".into()));
        assert_eq!(routine_status(&json!({ "paused": "Two runs failed" })).1, "Paused");
        assert_eq!(routine_status(&json!({})).1, "Needs approval");
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(enc("bad name&x"), "bad%20name%26x");
    }

    #[test]
    fn colours_read_from_hex() {
        assert_eq!(hex("#a23b3b"), Color32::from_rgb(0xa2, 0x3b, 0x3b));
    }

    #[test]
    fn short_values_name_their_wire() {
        let n = json!({ "f": { "input": "{{n2.text}}", "long": "abcdefghijklmnopqrstuvwxyz" } });
        assert_eq!(short(&n, "input"), "from n2.text");
        assert_eq!(short(&n, "long"), "abcdefghijklmnopqrstuv...");
    }
}
